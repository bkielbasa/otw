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
    ApiContext, ApiOutcome, GuestMemory,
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

const STATUS_SUCCESS: u64 = 0;
const STATUS_PENDING: u64 = 0x103;
const STATUS_PIPE_BROKEN: u64 = 0xC000_014B;
const STATUS_CANCELLED: u64 = 0xC000_0120;
const STATUS_END_OF_FILE: u64 = 0xC000_0011;
const STATUS_FILE_LOCK_CONFLICT: u64 = 0xC000_0054;

#[derive(Clone, Debug)]
enum Op {
    Read { buffer: u32, len: u32 },
    Connect,
}

#[derive(Clone, Debug)]
struct Pending {
    handle: u32,
    overlapped: u32,
    op: Op,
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
        "DisconnectNamedPipe" | "CancelIo" | "CloseHandle" | "UnmapViewOfFile" | "GetFileType" | "GetProcessId" => 1,
        "ReadFile" | "WriteFile" | "MapViewOfFile" => 5,
        "SetHandleInformation" | "OpenProcess" | "OpenFileMappingW" | "OpenFileMappingA" => 3,
        "GetOverlappedResult" | "CreateIoCompletionPort" | "SetNamedPipeHandleState" => 4,
        "GetOverlappedResultEx" => 5,
        "GetQueuedCompletionStatus" | "GetNamedPipeInfo" | "NtQueryObject" | "NtQuerySection" => 5,
        "GetQueuedCompletionStatusEx" | "PeekNamedPipe" | "CreateFileMappingW" | "CreateFileMappingA" | "MapViewOfFileEx" => 6,
        "CreateFileW" | "CreateFileA" | "DuplicateHandle" => 7,
        _ => return None,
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

fn pipe_name(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u32, wide: bool) -> Option<String> {
    pipe_name_in(memory, va, wide).map(|name| pipe_key(ctx, &name))
}

/// The name a call passes at `va`: UTF-16 for a W function, else in the
/// ANSI code page. (Read as UTF-8, an A call's name with a character
/// outside ASCII, "é" as 0xE9, named another object than the W call's,
/// #1506.)
pub(crate) fn name_in(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> String {
    if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, va))
    } else {
        crate::win32::unicode::ansi_to_string(&crate::win32::read_cstr(memory, va))
    }
}

/// Whether `object` is a section: of the paging file, reserved or a file's
/// (#1507).
fn is_section(object: Option<&Object>) -> bool {
    matches!(object, Some(Object::Section { .. } | Object::ReservedSection { .. } | Object::FileMapping { .. }))
}

fn pipe_name_in(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> Option<String> {
    if va == 0 {
        return None;
    }
    let name = name_in(memory, va, wide);
    let lower = name.to_ascii_lowercase();
    (lower.starts_with("\\\\.\\pipe\\") || lower.starts_with("\\\\?\\pipe\\")).then_some(lower)
}

/// The OVERLAPPED fields: Internal, InternalHigh, hEvent.
fn overlapped_fields(memory: &dyn GuestMemory, overlapped: u32) -> (u32, u32, u32) {
    let size = memory.ptr_size();
    (overlapped, overlapped + size, overlapped + 2 * size + 8)
}

/// What a pipe end has for a reader wanting `len` bytes: data, the end of
/// the pipe (`Err`), or nothing yet.
fn take(pipe: u64, side: usize, len: u32, peek: bool) -> Option<Result<Vec<u8>, u32>> {
    kobj::with(|k| {
        // (Gone with the last handle to either end, #1504: this one's
        // closed meanwhile by another thread.)
        let Some(p) = k.pipes.get_mut(&pipe) else {
            return Some(Err(ERROR_BROKEN_PIPE));
        };
        let inbound = &mut p.inbound[side];
        if !inbound.is_empty() {
            let n = (len as usize).min(inbound.len());
            let bytes: Vec<u8> = if peek { inbound.iter().take(n).copied().collect() } else { inbound.drain(..n).collect() };
            if !peek {
                if let Some(written) = p.written[side] {
                    kobj::note_pipe_wait(written);
                }
                p.written[side] = (!p.inbound[side].is_empty()).then(std::time::Instant::now);
            }
            return Some(Ok(bytes));
        }
        if p.closed[1 - side] || p.closed[side] {
            return Some(Err(ERROR_BROKEN_PIPE));
        }
        None
    })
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

/// Queue a completion packet on a port of this process and wake a waiter.
/// One for a port closed already is dropped, as on Windows (#1490).
pub(crate) fn post(ctx: &ApiContext, port: u32, bytes: u32, key: u64, overlapped: u64) {
    let mut shared = ctx.shared.borrow_mut();
    if sync::closed_in(&shared.sync, port) {
        return;
    }
    if let Some(queue) = shared.nt.ports.get_mut(&port) {
        queue.push_back((bytes, key, overlapped, std::time::Instant::now()));
    }
    drop(shared);
    sync::signal(ctx, port);
}

/// An overlapped operation starts: as on Windows, its event is unset
/// first. Qt's pipe reader reads at once what is there (the event set),
/// then starts a read that waits; left set, the event woke the reader's
/// thread-pool wait at once, GetOverlappedResult said ERROR_IO_INCOMPLETE,
/// and Qt took the pipe for broken: NotepadNext's single-instance server
/// hung up on the second copy after its first frame (#35).
fn start(ctx: &ApiContext, memory: &mut dyn GuestMemory, overlapped: u32) {
    if overlapped == 0 {
        return;
    }
    let (internal, _, event_at) = overlapped_fields(memory, overlapped);
    // Its status is STATUS_PENDING from the start: a call that fails at
    // once (a broken pipe, ERROR_PIPE_CONNECTED) leaves it so
    // (`eof1191.c share1258`, #1258).
    let _ = memory.write_ptr(internal, STATUS_PENDING);
    let event = memory.read_ptr(event_at).unwrap_or(0) as u32 & !1;
    if event != 0 {
        sync::reset_event(&mut ctx.shared.borrow_mut().sync, event);
    }
}

/// Finish an overlapped operation: its status and byte count, its event,
/// and a packet for the handle's completion port.
fn complete(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, overlapped: u32, status: u64, bytes: u32, at_once: bool) {
    if overlapped == 0 {
        return;
    }
    let (internal, high, event_at) = overlapped_fields(memory, overlapped);
    let _ = memory.write_ptr(internal, status);
    let _ = memory.write_ptr(high, bytes as u64);
    let event = memory.read_ptr(event_at).unwrap_or(0) as u32;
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
        post(ctx, port, bytes, key, u64::from(overlapped));
    } else {
        kobj::with(|k| k.post_packet(owner, (port, bytes, key, u64::from(overlapped))));
    }
}

/// Finish the overlapped operations whose data or peer has come. Returns
/// whether any finished.
pub fn poll(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    let packets = kobj::take_packets(pid(ctx));
    let posted = !packets.is_empty();
    for (port, bytes, key, overlapped) in packets {
        if trace(ctx) {
            eprintln!("[ipc {}] packet for port {port:#x}: {bytes} key {key:#x} overlapped {overlapped:#x}", pid(ctx));
        }
        post(ctx, port, bytes, key, overlapped);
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
        let finished = match pipe_end(ctx, op.handle) {
            None => Some((STATUS_CANCELLED, Vec::new())),
            Some((pipe, side)) => match op.op {
                Op::Connect => kobj::with(|k| k.pipes.get(&pipe).is_some_and(|p| p.connected)).then(|| (STATUS_SUCCESS, Vec::new())),
                Op::Read { len, .. } => match take(pipe, side, len, false) {
                    Some(Ok(bytes)) => Some((STATUS_SUCCESS, bytes)),
                    Some(Err(_)) => Some((STATUS_PIPE_BROKEN, Vec::new())),
                    None => None,
                },
            },
        };
        match finished {
            Some((status, bytes)) => {
                done.push((op.clone(), status, bytes));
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
    for (op, status, bytes) in done {
        if let Op::Read { buffer, .. } = op.op {
            let _ = memory.write_bytes(buffer, &bytes);
        }
        if trace(ctx) {
            eprintln!("[ipc {}] {:?} on {:#x} done: {status:#x}, {} bytes", pid(ctx), op.op, op.handle, bytes.len());
        }
        complete(ctx, &mut *memory, op.handle, op.overlapped, status, bytes.len() as u32, false);
    }
    finished
}

/// Whether there are overlapped operations waiting.
pub fn has_pending(ctx: &ApiContext) -> bool {
    !ctx.shared.borrow().ipc.pending.is_empty()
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

fn cancel(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, overlapped: Option<u32>) -> bool {
    let cancelled: Vec<Pending> = {
        let mut shared = ctx.shared.borrow_mut();
        let (gone, keep) = std::mem::take(&mut shared.ipc.pending)
            .into_iter()
            .partition(|p| p.handle == handle && overlapped.is_none_or(|o| o == p.overlapped));
        shared.ipc.pending = keep;
        gone
    };
    for op in &cancelled {
        complete(ctx, memory, op.handle, op.overlapped, STATUS_CANCELLED, 0, false);
    }
    !cancelled.is_empty()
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
pub(crate) fn section_basic_information(memory: &mut dyn GuestMemory, buffer: u32, length: u32, returned: u32, size: u64) -> u64 {
    let ptr = memory.ptr_size() as usize;
    let needed = 2 * ptr + 8;
    if returned != 0 {
        let _ = memory.write_u32(returned, needed as u32);
    }
    if (length as usize) < needed {
        return 0xC000_0004; // STATUS_INFO_LENGTH_MISMATCH
    }
    let mut bytes = vec![0u8; needed];
    bytes[ptr..ptr + 4].copy_from_slice(&0x0800_0000u32.to_le_bytes()); // SEC_COMMIT
    bytes[2 * ptr..].copy_from_slice(&size.to_le_bytes());
    let _ = memory.write_bytes(buffer, &bytes);
    0
}

/// The kernel's name for the type of object a handle names.
fn object_type(ctx: &ApiContext, handle: u32) -> &'static str {
    let me = pid(ctx);
    let shared = kobj::with(|k| match k.get(me, handle) {
        Some(Object::Section { .. } | Object::ReservedSection { .. } | Object::FileMapping { .. }) => Some("Section"),
        Some(Object::Thread { .. }) => Some("Thread"),
        Some(Object::PipeEnd { .. }) => Some("File"),
        Some(Object::Process { .. }) => Some("Process"),
        Some(Object::File { .. }) => Some("File"),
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
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let fail = |code: u32, value: u64| {
        set_error(ctx, code);
        Some(ApiOutcome::wide(value, count))
    };
    let me = pid(ctx);
    let ours = |handle: u32| kobj::with(|k| k.owns(me, handle));
    match name {
        // ── Pipes ──
        "CreatePipe" => {
            // (&read, &write, attributes, size): an anonymous pipe, read
            // at its first end and written at its second.
            let (read, write) = kobj::with(|k| {
                let pipe = k.new_pipe("");
                if let Some(pipe) = k.pipes.get_mut(&pipe) {
                    pipe.connected = true;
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
            if inherits(memory, p(2)) {
                kobj::with(|k| {
                    k.set_inheritable(me, read, true);
                    k.set_inheritable(me, write, true);
                });
            }
            let _ = memory.write_ptr(p(0), read as u64);
            let _ = memory.write_ptr(p(1), write as u64);
            if trace(ctx) {
                eprintln!("[ipc {me}] CreatePipe = {read:#x} (read), {write:#x} (write)");
            }
            set_error(ctx, 0);
            ok(1)
        }
        "CreateNamedPipeW" | "CreateNamedPipeA" => {
            // (name, open mode, pipe mode, instances, out size, in size, timeout, attributes)
            let Some(pipe_name) = pipe_name_in(memory, p(0), name.ends_with('W')).map(|n| pipe_key(ctx, &n)) else {
                return fail(123, u32::MAX as u64);
            };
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
                return fail(ERROR_ACCESS_DENIED, u32::MAX as u64);
            }
            let made = kobj::with(|k| {
                let pipe = k.new_pipe(&pipe_name);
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
                return fail(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES, u32::MAX as u64);
            };
            if inherits(memory, p(7)) {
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
                    crate::win32::security::api::secure_new_object(ctx, memory, object, p(7));
                }
            }
            if trace(ctx) {
                eprintln!("[ipc {me}] CreateNamedPipe {pipe_name} = {handle:#x}");
            }
            set_error(ctx, 0);
            ok(handle as u64)
        }
        // (CreateFileA of a pipe's name went to the files and found none,
        // #1506.)
        "CreateFileW" | "CreateFileA" => {
            // (name, access, share, attributes, disposition, flags, template)
            let pipe_name = pipe_name(ctx, memory, p(0), name == "CreateFileW")?;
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
                    return fail(ERROR_ACCESS_DENIED, u32::MAX as u64);
                }
            }
            let handle = kobj::with(|k| {
                let pipe = k.listening_pipe(&pipe_name)?;
                k.pipes.get_mut(&pipe)?.connected = true;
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
                return fail(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES, u32::MAX as u64);
            }
            let Some(Some(handle)) = handle else {
                let exists = kobj::with(|k| k.pipe_exists(&pipe_name));
                return fail(if exists { ERROR_PIPE_BUSY } else { ERROR_FILE_NOT_FOUND }, u32::MAX as u64);
            };
            if inherits(memory, p(3)) {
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
            let (pipe, _) = pipe_end(ctx, p(0))?;
            start(ctx, memory, p(1));
            let connected = kobj::with(|k| k.pipes.get(&pipe).is_some_and(|p| p.connected));
            if connected {
                return fail(ERROR_PIPE_CONNECTED, 0);
            }
            if p(1) != 0 {
                let (internal, _, _) = overlapped_fields(memory, p(1));
                let _ = memory.write_ptr(internal, STATUS_PENDING);
                ctx.shared.borrow_mut().ipc.pending.push(Pending { handle: p(0), overlapped: p(1), op: Op::Connect });
                return fail(ERROR_IO_PENDING, 0);
            }
            while !kobj::with(|k| k.pipes.get(&pipe).is_some_and(|p| p.connected)) {
                // Off the CPU while it waits, if it can (the call is made
                // again).
                if sync::nap_off_cpu(ctx, memory, 5) {
                    return ok(0);
                }
                if !nap(ctx, memory) {
                    return fail(ERROR_OPERATION_ABORTED, 0);
                }
            }
            ok(1)
        }
        "DisconnectNamedPipe" | "SetNamedPipeHandleState" => {
            pipe_end(ctx, p(0))?;
            ok(1)
        }
        // (name, timeout): whether a server listens on it now. Firefox's
        // background tasks ask with the ANSI name.
        "WaitNamedPipeW" | "WaitNamedPipeA" => {
            let Some(pipe_name) = pipe_name_in(memory, p(0), name == "WaitNamedPipeW").map(|n| pipe_key(ctx, &n)) else {
                return fail(ERROR_FILE_NOT_FOUND, 0);
            };
            let ready = kobj::with(|k| k.listening_pipe(&pipe_name).is_some());
            if ready {
                ok(1)
            } else {
                fail(ERROR_FILE_NOT_FOUND, 0)
            }
        }
        "GetNamedPipeInfo" => {
            pipe_end(ctx, p(0))?;
            for (i, value) in [(1, 0u32), (2, 0x1000), (3, 0x1000), (4, 1)] {
                if p(i) != 0 {
                    let _ = memory.write_u32(p(i), value);
                }
            }
            ok(1)
        }
        "PeekNamedPipe" => {
            // (pipe, buffer, size, &read, &available, &left)
            let (pipe, side) = pipe_end(ctx, p(0))?;
            let available = kobj::with(|k| k.pipes.get(&pipe).map(|p| p.inbound[side].len() as u32)).unwrap_or(0);
            let bytes = match take(pipe, side, p(2), true) {
                Some(Ok(bytes)) => bytes,
                Some(Err(code)) => return fail(code, 0),
                None => Vec::new(),
            };
            if p(1) != 0 {
                let _ = memory.write_bytes(p(1), &bytes);
            }
            for (i, value) in [(3, bytes.len() as u32), (4, available), (5, 0)] {
                if p(i) != 0 {
                    let _ = memory.write_u32(p(i), value);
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
            start(ctx, memory, p(4));
            // The count is 0 until it is done: a read that pends says 0
            // (`eof1191.c share1258`, #1258).
            if p(3) != 0 {
                let _ = memory.write_u32(p(3), 0);
            }
            loop {
                match take(pipe, side, p(2), false) {
                    Some(Ok(bytes)) => {
                        let _ = memory.write_bytes(p(1), &bytes);
                        if p(3) != 0 {
                            let _ = memory.write_u32(p(3), bytes.len() as u32);
                        }
                        complete(ctx, memory, p(0), p(4), STATUS_SUCCESS, bytes.len() as u32, true);
                        set_error(ctx, 0);
                        return ok(1);
                    }
                    Some(Err(code)) => {
                        if p(3) != 0 {
                            let _ = memory.write_u32(p(3), 0);
                        }
                        return fail(code, 0);
                    }
                    None if p(4) != 0 => {
                        let (internal, _, _) = overlapped_fields(memory, p(4));
                        let _ = memory.write_ptr(internal, STATUS_PENDING);
                        ctx.shared.borrow_mut().ipc.pending.push(Pending {
                            handle: p(0),
                            overlapped: p(4),
                            op: Op::Read { buffer: p(1), len: p(2) },
                        });
                        return fail(ERROR_IO_PENDING, 0);
                    }
                    None => {
                        if sync::nap_off_cpu(ctx, memory, 5) {
                            return ok(0);
                        }
                        if !nap(ctx, memory) {
                            return fail(ERROR_OPERATION_ABORTED, 0);
                        }
                    }
                }
            }
        }
        "WriteFile" => {
            // (handle, buffer, length, &written, overlapped)
            pipe_end(ctx, p(0))?;
            if is_pipe_read_end(ctx, p(0)) {
                return fail(ERROR_ACCESS_DENIED, 0);
            }
            start(ctx, memory, p(4));
            // 0 written if it fails (a broken pipe, #1258).
            if p(3) != 0 {
                let _ = memory.write_u32(p(3), 0);
            }
            let bytes = memory.read_bytes(p(1), p(2) as usize).unwrap_or_default();
            let written = match pipe_write(ctx, p(0), &bytes)? {
                Ok(written) => written as u32,
                Err(code) => return fail(code, 0),
            };
            if p(3) != 0 {
                let _ = memory.write_u32(p(3), written);
            }
            complete(ctx, memory, p(0), p(4), STATUS_SUCCESS, written, true);
            set_error(ctx, 0);
            ok(1)
        }
        "GetOverlappedResult" | "GetOverlappedResultEx" => {
            // (handle, overlapped, &bytes, wait | timeout[, alertable]).
            // What the OVERLAPPED says, for any handle: OTW's file I/O
            // completes in the call, and a pipe closed while its I/O was
            // under way (LibreOffice's, as it ends its pipe thread: #482)
            // completes nothing more, as Windows cancels it.
            let pipe = pipe_end(ctx, p(0)).is_some();
            let (internal, high, _) = overlapped_fields(memory, p(1));
            let wait = if name == "GetOverlappedResult" { p(3) != 0 } else { p(3) != 0 };
            loop {
                if pipe {
                    poll(ctx, memory);
                }
                let status = memory.read_ptr(internal).unwrap_or(0);
                if status != STATUS_PENDING {
                    let bytes = memory.read_ptr(high).unwrap_or(0) as u32;
                    if p(2) != 0 {
                        let _ = memory.write_u32(p(2), bytes);
                    }
                    return match status {
                        STATUS_SUCCESS => ok(1),
                        STATUS_CANCELLED => fail(ERROR_OPERATION_ABORTED, 0),
                        STATUS_END_OF_FILE => fail(ERROR_HANDLE_EOF, 0),
                        // A read a lock refused (eof1191.c, #1206).
                        STATUS_FILE_LOCK_CONFLICT => fail(crate::win32::locks::ERROR_LOCK_VIOLATION, 0),
                        _ if pipe => fail(ERROR_BROKEN_PIPE, 0),
                        _ => fail(ERROR_GEN_FAILURE, 0),
                    };
                }
                if !wait {
                    return fail(ERROR_IO_INCOMPLETE, 0);
                }
                if !pipe {
                    return fail(ERROR_OPERATION_ABORTED, 0);
                }
                // Off the CPU while it waits, if it can (the call is made
                // again), as a blocking connect or read: napping here
                // (Sleep(1), which only marks the thread to come off)
                // kept the CPU from every other thread of the process.
                // LibreOffice's pipe thread waits so for a second copy to
                // connect, and its main thread never ran again (#482).
                if sync::nap_off_cpu(ctx, memory, 5) {
                    return ok(0);
                }
                if !nap(ctx, memory) {
                    return fail(ERROR_OPERATION_ABORTED, 0);
                }
            }
        }
        "CancelIo" | "CancelIoEx" => {
            if pipe_end(ctx, p(0)).is_none() {
                return None;
            }
            let overlapped = (name == "CancelIoEx" && p(1) != 0).then_some(p(1));
            if cancel(ctx, memory, p(0), overlapped) {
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
            let overlapped = memory.read_ptr(p(3)).unwrap_or(0) as u32;
            if outcome.value != 0 && overlapped != 0 {
                // A file's read that waited for its packet (#1238).
                crate::win32::kernel32::packet_taken(ctx, memory, u64::from(overlapped));
                // A finished operation that failed.
                let status = memory.read_ptr(overlapped).unwrap_or(0);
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
            while first && removed < p(2) {
                let entry = p(1) + removed * stride;
                let bytes = memory.read_u32(scratch).unwrap_or(0);
                let key = memory.read_ptr(scratch + 8).unwrap_or(0);
                let overlapped = memory.read_ptr(scratch + 16).unwrap_or(0);
                // A file's packet: its OVERLAPPED's status is the entry's
                // Internal (eof1191.c, #1238).
                let status = crate::win32::kernel32::packet_taken(ctx, memory, overlapped).unwrap_or(0);
                let _ = memory.write_ptr(entry, key);
                let _ = memory.write_ptr(entry + size, overlapped);
                let _ = memory.write_ptr(entry + 2 * size, status);
                let _ = memory.write_u32(entry + 3 * size, bytes);
                removed += 1;
                let more = ctx.shared.borrow().nt.ports.get(&p(0)).is_some_and(|q| !q.is_empty());
                if !more {
                    break;
                }
                let next = crate::win32::nt::call(ctx, memory, "GetQueuedCompletionStatus", &[arg(0), scratch as u64, (scratch + 8) as u64, (scratch + 16) as u64, 0])?;
                first = next.value != 0 || memory.read_ptr(scratch + 16).unwrap_or(0) != 0;
            }
            ctx.shared.borrow_mut().heap.free(scratch);
            if p(3) != 0 {
                let _ = memory.write_u32(p(3), removed);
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
            let section_name = (p(5) != 0)
                .then(|| name_in(memory, p(5), name == "CreateFileMappingW"))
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
            if inherits(memory, p(1)) {
                kobj::with(|k| k.set_inheritable(me, handle, true));
            }
            // The handle's rights follow the protection (#1368: `access`).
            if let Some(granted) = sync::access::on_create_mapping(protect) {
                sync::access::set_of(ctx, sync::access::Kind::Section, handle, granted);
            }
            if let Some(key) = &section_name {
                kobj::secure_default(ctx, key, handle);
                let id = kobj::with(|k| k.object_id(me, handle)).unwrap_or(0);
                crate::win32::security::api::secure_new_object(ctx, memory, crate::win32::security::object_acl::Object::Kernel(id), p(1));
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
            let section_name = name_in(memory, p(2), name == "OpenFileMappingW");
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
            cancel(ctx, memory, p(0), None);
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
            let _ = memory.write_u32(p(1), u32::from(inherit));
            ok(1)
        }
        "DuplicateHandle" => {
            // (source process, handle, target process, &new, access, inherit, options)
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
                if let Err(error) = crate::win32::remote::share_out(ctx, source, p(1), ERROR_ACCESS_DENIED) {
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
                if trace(ctx) {
                    eprintln!("[ipc {me}] DuplicateHandle {:#x} of {source} into {target} = {new:x?}", p(1));
                }
                if p(3) != 0 {
                    let _ = memory.write_ptr(p(3), new.unwrap_or(0) as u64);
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
                if p(3) != 0 {
                    let _ = memory.write_ptr(p(3), new as u64);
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
                if p(3) != 0 {
                    let _ = memory.write_ptr(p(3), new as u64);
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
                        if p(3) != 0 {
                            let _ = memory.write_ptr(p(3), u64::from(new));
                        }
                        return ok(1);
                    }
                    Err(Some(error)) => return fail(error, 0),
                    Err(None) => {}
                }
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
                if p(3) != 0 {
                    let _ = memory.write_ptr(p(3), new.unwrap_or(0) as u64);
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
                if p(3) != 0 {
                    let _ = memory.write_ptr(p(3), new as u64);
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
                    if p(3) != 0 {
                        let _ = memory.write_ptr(p(3), new as u64);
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
                if p(3) != 0 {
                    let _ = memory.write_ptr(p(3), u64::from(copy));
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
            // (access, inherit, id)
            let wanted = p(2);
            if wanted != 1 && wanted != me && !kobj::known_process(wanted) {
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
            let handle = sync::open_process(ctx, wanted);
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
            })?;
            if p(1) != 0 {
                return ok(0xC000_0003); // STATUS_INVALID_INFO_CLASS
            }
            ok(section_basic_information(memory, p(2), p(3), p(4), size))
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
            if p(4) != 0 {
                let _ = memory.write_u32(p(4), needed);
            }
            if p(3) < needed {
                return ok(0xC000_0004); // STATUS_INFO_LENGTH_MISMATCH
            }
            let _ = memory.write_bytes(p(2), &vec![0u8; header as usize]);
            let length = 2 * units.len() as u16;
            let _ = memory.write_bytes(p(2), &[length.to_le_bytes(), (length + 2).to_le_bytes()].concat());
            let _ = memory.write_ptr(p(2) + size, (p(2) + header) as u64);
            crate::win32::unicode::write_wide(memory, p(2) + header, &units, true);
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
/// error when the reader is gone.
pub fn pipe_write(ctx: &ApiContext, handle: u32, bytes: &[u8]) -> Option<Result<usize, u32>> {
    let (pipe, side) = pipe_end(ctx, handle)?;
    let written = kobj::with(|k| {
        let p = k.pipes.get_mut(&pipe)?;
        if p.closed[1 - side] {
            return None;
        }
        if p.inbound[1 - side].is_empty() {
            p.written[1 - side] = Some(std::time::Instant::now());
        }
        p.inbound[1 - side].extend(bytes.iter().copied());
        Some(bytes.len())
    });
    let Some(written) = written else {
        return Some(Err(ERROR_NO_DATA));
    };
    kobj::notify_pipe(pipe, 1 - side);
    Some(Ok(written))
}

/// Read up to `len` bytes from a pipe end of this process, waiting for
/// some (the C library's standard input): None when `handle` is not one,
/// `ERROR_BROKEN_PIPE` once the writers are gone and it is empty.
pub fn pipe_read(ctx: &ApiContext, handle: u32, len: u32) -> Option<Result<Vec<u8>, u32>> {
    let (pipe, side) = pipe_end(ctx, handle)?;
    loop {
        let generation = kobj::generation();
        if let Some(result) = take(pipe, side, len, false) {
            return Some(result);
        }
        crate::kernel::lock::unlocked(|| kobj::wait_change(generation, std::time::Duration::from_millis(50)));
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
    let made = crate::win32::xp::dispatch(ctx, memory, "CreateFileMappingW", &[arg(0), arg(1), arg(2), arg(3), arg(4), 0]).map_or(0, |outcome| outcome.value);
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
        }
        let given = kobj::with(|k| match k.get(me, handle) {
            // The object's own host file (#1500).
            Some(Object::File { file, path }) => Some(Given::File(file.clone(), path.clone())),
            Some(&Object::Thread { id, pid }) => Some(Given::Thread(id, pid)),
            Some(Object::FileMapping { file, path, size, protect }) => Some(Given::Mapping(file.clone(), path.clone(), *size, *protect)),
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

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn closing_a_shared_handle_gives_up_its_file_locks() {
        // A handle another process passed in (a kernel object) is closed
        // here, not in KERNEL32: its byte-range locks go with it, as with
        // any other handle.
        let ctx = ApiContext::default();
        let pid = ctx.shared.borrow().pid;
        let handle = kobj::with(|k| k.new_job(pid).unwrap());
        let file = "C:\\ipc-test\\inherited.db";
        crate::win32::locks::with(|locks| locks.lock(file, (pid, handle), 0, 10, true)).unwrap();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        assert!(call(&ctx, &mut memory, "CloseHandle", &[handle as u64]).is_some());
        let other = crate::win32::tid::next_id();
        assert_eq!(crate::win32::locks::with(|locks| locks.lock(file, (other, 0x10), 0, 10, true)), Ok(()));
        crate::win32::locks::with(|locks| locks.release(other, None));
    }

    type Piece = (std::sync::Arc<crate::kernel::memory::SharedMemory>, usize, u32);

    /// A 64-bit process's memory where section views are real: what one
    /// view writes, every view of the same memory reads.
    #[derive(Default)]
    struct Views {
        plain: std::collections::BTreeMap<u32, u8>,
        views: std::collections::BTreeMap<u32, Piece>,
        /// A 32-bit process (4-byte pointers).
        narrow: bool,
    }

    impl Views {
        fn free(&self, at: u32, size: u32) -> bool {
            let end = u64::from(at) + u64::from(size.max(1));
            !self.views.iter().any(|(&base, (_, _, length))| u64::from(at) < u64::from(base) + u64::from(*length) && u64::from(base) < end)
        }

        fn view_of(&self, va: u32) -> Option<*mut u8> {
            let (&base, (memory, offset, size)) = self.views.range(..=va).next_back()?;
            (va - base < *size).then(|| memory.pointer(offset + (va - base) as usize))
        }
    }

    impl GuestMemory for Views {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some(
                (0..len as u32)
                    .map(|i| match self.view_of(va + i) {
                        // SAFETY: inside the view's memory.
                        Some(pointer) => unsafe { *pointer },
                        None => self.plain.get(&(va + i)).copied().unwrap_or(0),
                    })
                    .collect(),
            )
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                match self.view_of(va + i as u32) {
                    // SAFETY: inside the view's memory.
                    Some(pointer) => unsafe { *pointer = b },
                    None => {
                        self.plain.insert(va + i as u32, b);
                    }
                }
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            if self.narrow { 4 } else { 8 }
        }
        // (Room is wherever no view is: the first free page from
        // 0x2000_1000, not on 64 KiB, as a back end may find it.)
        fn map_region(&mut self, _preferred: u32, size: u32) -> Option<u32> {
            let mut at = 0x2000_1000;
            while !self.free(at, size) {
                at = at.checked_add(0x1000)?;
            }
            Some(at)
        }
        fn map_exact(&mut self, va: u32, size: u32) -> bool {
            self.free(va, size)
        }
        fn unmap(&mut self, _va: u32, _size: u32) -> bool {
            true
        }
        fn map_section(&mut self, memory: std::sync::Arc<crate::kernel::memory::SharedMemory>, offset: usize, size: u32, preferred: u32) -> Option<u32> {
            // At `preferred` when it is free, else the first free page
            // above it, as the bare-metal back end finds room.
            let mut at = preferred & !0xFFF;
            while !self.free(at, size) {
                at = at.checked_add(0x1000)?;
            }
            self.views.insert(at, (memory, offset, size));
            Some(at)
        }
        fn unmap_section(&mut self, va: u32) -> bool {
            self.views.remove(&va).is_some()
        }
    }

    #[test]
    fn a_32_bit_program_maps_a_paging_file_section_with_map_view_of_file_ex() {
        // 32-bit Firefox's shared memory (#172): CreateFileMappingW(-1,
        // 4 bytes), then MapViewOfFileEx(section, read/write, 0, 0, 4,
        // NULL), through the 32-bit dispatch.
        let ctx = ApiContext::default();
        let mut m = Views { narrow: true, ..Views::default() };
        // As the CPU back end calls a 32-bit import (MapViewOfFileEx went
        // to `misc`, which knew only `xp`'s mappings).
        let kernel32 = |m: &mut Views, name: &str, args: &[u32]| {
            use crate::kernel::syscall::{Args, SystemCalls};
            SystemCalls::call(&ctx, m, "kernel32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), &Args::narrow(args), 0).map(|o| o.value)
        };
        let section = kernel32(&mut m, "CreateFileMappingW", &[u32::MAX, 0, 4, 0, 4, 0]).unwrap();
        assert_ne!(section, 0);
        let view = kernel32(&mut m, "MapViewOfFileEx", &[section, 6, 0, 0, 4, 0]).unwrap();
        assert_ne!(view, 0, "error {}", ctx.shared.borrow().last_error);
        m.write_bytes(view, b"ok").unwrap();
        let again = kernel32(&mut m, "MapViewOfFile", &[section, 6, 0, 0, 4]).unwrap();
        assert_eq!(m.read_bytes(again, 2).unwrap(), b"ok", "the same memory");
    }

    /// What NSIS's UAC plug-in does between an installer and the
    /// elevated copy of itself it started (NotepadNext's installer, both
    /// 32-bit): the unelevated one makes a section with no name, gives
    /// the elevated one a handle to it with DuplicateHandle into that
    /// process, and tells it the handle's number in a window message; the
    /// elevated one maps that number and both have the same memory.
    #[test]
    fn a_32_bit_programs_unnamed_section_given_to_another_process_is_the_same_memory_there() {
        let outer_pid = crate::win32::tid::next_id();
        let inner_pid = crate::win32::tid::next_id();
        let outer = ApiContext::default();
        outer.shared.borrow_mut().pid = outer_pid;
        let inner = ApiContext::default();
        inner.shared.borrow_mut().pid = inner_pid;
        let (mut om, mut im) = (Views { narrow: true, ..Views::default() }, Views { narrow: true, ..Views::default() });
        let kernel32 = |ctx: &ApiContext, m: &mut Views, name: &str, args: &[u32]| {
            use crate::kernel::syscall::{Args, SystemCalls};
            SystemCalls::call(ctx, m, "kernel32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), &Args::narrow(args), 0).map(|o| o.value)
        };
        let section = kernel32(&outer, &mut om, "CreateFileMappingW", &[u32::MAX, 0, 4, 0, 0x100, 0]).unwrap();
        assert_ne!(section, 0);
        let view = kernel32(&outer, &mut om, "MapViewOfFile", &[section, 6, 0, 0, 0]).unwrap();
        assert_ne!(view, 0);
        om.write_bytes(view, b"/UAC").unwrap();
        // Into the elevated copy (the process handle ShellExecuteEx gave).
        let process = crate::win32::sync::open_process(&outer, inner_pid);
        assert_eq!(kernel32(&outer, &mut om, "DuplicateHandle", &[u32::MAX, section, process, 0x200, 0, 0, 2]), Some(1));
        let given = om.read_u32(0x200).unwrap();
        assert_ne!(given, 0);
        assert!(kobj::with(|k| k.owns(inner_pid, given)), "the handle is the other process's");
        let there = kernel32(&inner, &mut im, "MapViewOfFile", &[given, 6, 0, 0, 0]).unwrap();
        assert_ne!(there, 0, "error {}", inner.shared.borrow().last_error);
        assert_eq!(im.read_bytes(there, 4).unwrap(), b"/UAC");
        im.write_bytes(there + 4, b"done").unwrap();
        assert_eq!(om.read_bytes(view + 4, 4).unwrap(), b"done", "the same memory both ways");
        // The outer one closing its handle leaves the other's view and handle.
        kernel32(&outer, &mut om, "CloseHandle", &[section]);
        assert!(kobj::with(|k| k.owns(inner_pid, given)));
        kernel32(&inner, &mut im, "CloseHandle", &[given]);
    }

    #[test]
    fn a_second_process_finds_a_named_section_and_reads_what_the_first_wrote() {
        // #35: Qt's SingleApplication (QSharedMemory): the first NotepadNext
        // makes a named paging-file section and notes itself in it; the
        // second makes one of the same name, gets ERROR_ALREADY_EXISTS and
        // the same memory, and reads whom to hand its file to.
        let first = ApiContext::default();
        first.shared.borrow_mut().x64 = true;
        let first_pid = first.shared.borrow().pid;
        let second = ApiContext::default();
        second.shared.borrow_mut().x64 = true;
        let (mut fm, mut sm) = (Views::default(), Views::default());
        let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
        let name: Vec<u8> = "qipc_sharedmemory_otwtest35\0".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        fm.write_bytes(0x100, &name).unwrap();
        sm.write_bytes(0x100, &name).unwrap();
        let mine = wide(call(&first, &mut fm, "CreateFileMappingW", &[u64::MAX, 0, 4, 0, 0x1000, 0x100]));
        assert_ne!(mine, 0);
        assert_eq!(first.shared.borrow().last_error, 0, "a new section");
        let view = wide(call(&first, &mut fm, "MapViewOfFile", &[mine, 6, 0, 0, 0])) as u32;
        fm.write_bytes(view, &first_pid.to_le_bytes()).unwrap();

        let theirs = wide(call(&second, &mut sm, "CreateFileMappingW", &[u64::MAX, 0, 4, 0, 0x1000, 0x100]));
        assert_ne!(theirs, 0);
        assert_eq!(second.shared.borrow().last_error, ERROR_ALREADY_EXISTS);
        let there = wide(call(&second, &mut sm, "MapViewOfFile", &[theirs, 6, 0, 0, 0])) as u32;
        assert_eq!(sm.read_u32(there).unwrap(), first_pid, "the first one's note");
        // And OpenFileMappingW by the name finds it too.
        let opened = wide(call(&second, &mut sm, "OpenFileMappingW", &[6, 0, 0x100]));
        assert_ne!(opened, 0);
        sm.write_bytes(there + 8, b"ack").unwrap();
        assert_eq!(fm.read_bytes(view + 8, 3).unwrap(), b"ack", "the same memory both ways");
        let close = |ctx: &ApiContext, m: &mut Views, handle: u64| {
            let _ = crate::win32::dispatch_with_memory(ctx, m, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName("CloseHandle".into()), &[handle as u32], 0);
        };
        close(&first, &mut fm, mine);
        close(&second, &mut sm, theirs);
        close(&second, &mut sm, opened);
    }

    #[test]
    fn a_reserved_section_mapped_twice_is_the_same_memory_in_both_views() {
        // The .NET runtime's executable memory (W^X): a 2 TiB section made
        // with SEC_RESERVE, each piece mapped to run and to write.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut m = Views::default();
        let wide = |outcome: Option<ApiOutcome>| outcome.and_then(|o| o.wide).unwrap();
        let section = wide(call(&ctx, &mut m, "CreateFileMappingA", &[u64::MAX, 0, 0x400_0040, 0x200, 0, 0]));
        assert_ne!(section, 0);
        let code = wide(call(&ctx, &mut m, "MapViewOfFileEx", &[section, 0x26, 0, 0, 0x1_0000, 0x5000_0000]));
        assert_eq!(code, 0x5000_0000, "where it was asked for");
        let writable = wide(call(&ctx, &mut m, "MapViewOfFile", &[section, 6, 0, 0, 0x1_0000])) as u32;
        assert_eq!(writable % 0x1_0000, 0, "on a 64 KiB boundary");
        assert_ne!(writable, 0x5000_0000);
        // Committing pages of a view: they are there already.
        assert_eq!(crate::win32::vmem::alloc(&ctx, &mut m, 0x5000_1000, 0x1000, 0x1000, 0x20), Ok(0x5000_1000));
        m.write_bytes(writable + 0x1234, b"jitted").unwrap();
        assert_eq!(m.read_bytes(0x5000_1234, 6).unwrap(), b"jitted");
        // The next piece is other memory.
        let next = wide(call(&ctx, &mut m, "MapViewOfFileEx", &[section, 0x26, 0, 0x1_0000, 0x1_0000, 0x5001_0000]));
        assert_eq!(next, 0x5001_0000);
        assert_eq!(m.read_bytes(0x5001_1234, 6).unwrap(), [0; 6]);
        // Asked for where a view is already: ERROR_INVALID_ADDRESS.
        assert_eq!(wide(call(&ctx, &mut m, "MapViewOfFileEx", &[section, 0x26, 0, 0, 0x1_0000, 0x5000_0000])), 0);
        assert_eq!(ctx.shared.borrow().last_error, 487);
        assert!(in_reserved_view(&ctx, 0x5000_8000));
        assert!(call(&ctx, &mut m, "UnmapViewOfFile", &[code]).is_some());
        assert!(!in_reserved_view(&ctx, 0x5000_8000));
        assert!(!m.views.contains_key(&0x5000_0000));
    }

    /// What Firefox's AudioIPC (audioipc2, over mio) does between the
    /// parent's cubeb server and a sandboxed content process (#145): the
    /// server makes an overlapped pipe (`FILE_FLAG_FIRST_PIPE_INSTANCE`),
    /// opens its client end itself, passes that end to the content process
    /// with `DuplicateHandle` and closes its own copy; both ends report to
    /// completion ports, the client's read waits, and the server's write
    /// finishes it in the other process, a packet for
    /// `GetQueuedCompletionStatusEx`.
    #[test]
    fn a_pipe_end_passed_to_another_process_completes_its_reads_on_that_ones_port() {
        let server_pid = crate::win32::tid::next_id();
        let client_pid = crate::win32::tid::next_id();
        let (server, mut sm) = crate::win32::nt6::testing::x64();
        server.shared.borrow_mut().pid = server_pid;
        let (client, mut cm) = crate::win32::nt6::testing::x64();
        client.shared.borrow_mut().pid = client_pid;
        let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
        let name: Vec<u8> = "\\\\.\\pipe\\LOCAL\\cubeb-pipe-otw-test-0\0".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        sm.write_bytes(0x100, &name).unwrap();
        // PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED
        let open_mode = 3 | 0x8_0000 | 0x4000_0000;
        let pipe = wide(call(&server, &mut sm, "CreateNamedPipeW", &[0x100, open_mode, 0, 1, 65536, 65536, 0, 0])) as u32;
        assert_ne!(pipe, u32::MAX);
        // A second first instance of the name is refused.
        assert_eq!(wide(call(&server, &mut sm, "CreateNamedPipeW", &[0x100, open_mode, 0, 1, 65536, 65536, 0, 0])), u32::MAX as u64);
        // The client end, opened by the server (overlapped).
        let end = wide(call(&server, &mut sm, "CreateFileW", &[0x100, 0xC000_0000, 0, 0, 3, 0x4000_0000, 0])) as u32;
        assert_ne!(end, u32::MAX);
        // To the content process, then closed here (DUPLICATE_SAME_ACCESS).
        let process = crate::win32::sync::open_process(&server, client_pid);
        assert_eq!(wide(call(&server, &mut sm, "DuplicateHandle", &[u64::MAX, end as u64, process as u64, 0x200, 0, 0, 2])), 1);
        let passed = sm.read_u32(0x200).unwrap();
        assert!(call(&server, &mut sm, "CloseHandle", &[end as u64]).is_some());
        assert!(kobj::with(|k| k.owns(client_pid, passed)));
        // Each end on its process's completion port.
        let client_port = wide(call(&client, &mut cm, "CreateIoCompletionPort", &[passed as u64, 0, 7, 0])) as u32;
        assert_ne!(client_port, 0);
        let server_port = wide(call(&server, &mut sm, "CreateIoCompletionPort", &[pipe as u64, 0, 9, 0])) as u32;
        assert_ne!(server_port, 0);
        // The client's read waits: nothing was written yet.
        let overlapped = 0x300;
        assert_eq!(wide(call(&client, &mut cm, "ReadFile", &[passed as u64, 0x400, 64, 0, overlapped])), 0);
        assert_eq!(client.shared.borrow().last_error, ERROR_IO_PENDING);
        assert_eq!(cm.read_u64(overlapped as u32).unwrap(), STATUS_PENDING);
        // The server writes (ClientConnect): it finished at once, and its own
        // port has the packet for it.
        sm.write_bytes(0x500, b"ClientConnect").unwrap();
        assert_eq!(wide(call(&server, &mut sm, "WriteFile", &[pipe as u64, 0x500, 13, 0x510, 0x600])), 1);
        assert_eq!(sm.read_u32(0x510), Some(13));
        assert_eq!(wide(call(&server, &mut sm, "GetQueuedCompletionStatus", &[server_port as u64, 0x700, 0x708, 0x710, 0])), 1);
        assert_eq!((sm.read_u32(0x700), sm.read_u64(0x708), sm.read_u64(0x710)), (Some(13), Some(9), Some(0x600)));
        // The client's port: the read, done, with the bytes in its buffer.
        // OVERLAPPED_ENTRY: key, overlapped, internal, bytes.
        assert_eq!(wide(call(&client, &mut cm, "GetQueuedCompletionStatusEx", &[client_port as u64, 0x800, 4, 0x880, 0, 0])), 1);
        assert_eq!(cm.read_u32(0x880), Some(1));
        assert_eq!((cm.read_u64(0x800), cm.read_u64(0x808), cm.read_u32(0x818)), (Some(7), Some(overlapped), Some(13)));
        assert_eq!(cm.read_bytes(0x400, 13).unwrap(), b"ClientConnect");
        assert_eq!(cm.read_u64(overlapped as u32), Some(STATUS_SUCCESS));
        // With FILE_SKIP_COMPLETION_PORT_ON_SUCCESS a write that finishes at
        // once posts nothing.
        assert_eq!(wide(call(&server, &mut sm, "SetFileCompletionNotificationModes", &[pipe as u64, 1])), 1);
        assert_eq!(wide(call(&server, &mut sm, "WriteFile", &[pipe as u64, 0x500, 6, 0x510, 0x600])), 1);
        assert_eq!(wide(call(&server, &mut sm, "GetQueuedCompletionStatusEx", &[server_port as u64, 0x800, 4, 0x880, 0, 0])), 0);
        // The content process's end closed: the server's next read sees the
        // pipe broken (how a stream's pipe tells the server it is gone).
        assert!(call(&client, &mut cm, "CloseHandle", &[passed as u64]).is_some());
        assert_eq!(wide(call(&server, &mut sm, "ReadFile", &[pipe as u64, 0x900, 64, 0, 0x980])), 0);
        assert_eq!(server.shared.borrow().last_error, ERROR_BROKEN_PIPE);
        assert!(call(&server, &mut sm, "CloseHandle", &[pipe as u64]).is_some());
    }

    /// Two packets taken at once by a 32-bit program (#248): mio's selector
    /// in Firefox's xul (AudioIPC, IPC) reads its `OVERLAPPED_ENTRY`s 16
    /// bytes apart. They used to be written 20 apart, so the second entry's
    /// `lpOverlapped` was the key of the packet after it: mio's waker, key
    /// `usize::MAX`, and xul locked a mutex at 0xffffffff.
    #[test]
    fn a_32_bit_program_gets_its_completion_entries_16_bytes_apart() {
        use crate::win32::nt6::testing::{call32, x86};
        let (ctx, mut memory) = x86();
        let port = call32(&ctx, &mut memory, "KERNEL32.dll", "CreateIoCompletionPort", &[u32::MAX, 0, 0, 0]) as u32;
        assert_ne!(port, 0);
        // A socket's packet (an even key, its OVERLAPPED), then the waker's
        // (key usize::MAX, no OVERLAPPED).
        assert_eq!(call32(&ctx, &mut memory, "KERNEL32.dll", "PostQueuedCompletionStatus", &[port, 5, 2, 0x4000]), 1);
        assert_eq!(call32(&ctx, &mut memory, "KERNEL32.dll", "PostQueuedCompletionStatus", &[port, 0, u32::MAX, 0]), 1);
        memory.write_bytes(0x800, &[0xCC; 0x40]).unwrap();
        assert_eq!(call32(&ctx, &mut memory, "KERNEL32.dll", "GetQueuedCompletionStatusEx", &[port, 0x800, 4, 0x880, 0, 0]), 1);
        assert_eq!(memory.read_u32(0x880), Some(2));
        // key, overlapped, internal, bytes: 4 bytes each.
        let entry = |memory: &mut crate::win32::nt6::testing::Sparse, at: u32| {
            (0..4).map(|i| memory.read_u32(at + 4 * i).unwrap()).collect::<Vec<_>>()
        };
        assert_eq!(entry(&mut memory, 0x800), [2, 0x4000, 0, 5]);
        assert_eq!(entry(&mut memory, 0x810), [u32::MAX, 0, 0, 0]);
        // Nothing past the two entries.
        assert_eq!(memory.read_u32(0x820), Some(0xCCCC_CCCC));
    }

    /// The same in a 64-bit process: entries 32 bytes apart (8-byte key,
    /// overlapped and internal, a DWORD and its padding).
    #[test]
    fn a_64_bit_program_gets_its_completion_entries_32_bytes_apart() {
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
        let port = wide(crate::win32::nt::call(&ctx, &mut memory, "CreateIoCompletionPort", &[u64::MAX, 0, 0, 0]));
        for (bytes, key, overlapped) in [(5, 2, 0x4000), (0, u64::MAX, 0)] {
            assert_eq!(wide(crate::win32::nt::call(&ctx, &mut memory, "PostQueuedCompletionStatus", &[port, bytes, key, overlapped])), 1);
        }
        assert_eq!(wide(call(&ctx, &mut memory, "GetQueuedCompletionStatusEx", &[port, 0x800, 4, 0x880, 0, 0])), 1);
        assert_eq!(memory.read_u32(0x880), Some(2));
        assert_eq!((memory.read_u64(0x800), memory.read_u64(0x808), memory.read_u32(0x818)), (Some(2), Some(0x4000), Some(5)));
        assert_eq!((memory.read_u64(0x820), memory.read_u64(0x828), memory.read_u32(0x838)), (Some(u64::MAX), Some(0), Some(0)));
        assert_eq!((overlapped_entry_size(4), overlapped_entry_size(8)), (16, 32));
    }

    /// The memory of a process whose only thread waits: `meanwhile` is
    /// done at each look (another process, outside it).
    struct Lone {
        memory: crate::win32::nt6::testing::Sparse,
        meanwhile: Box<dyn Fn()>,
    }
    impl GuestMemory for Lone {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.memory.ptr_size()
        }
        fn stopping(&self) -> bool {
            (self.meanwhile)();
            false
        }
    }

    #[test]
    fn a_lone_threads_endless_wait_on_an_overlapped_read_waits_for_the_other_end() {
        // #281: a process's only thread reads a pipe from another process
        // overlapped, then waits for good on the read's event. Nothing
        // else of the process can run, but the other end may still write:
        // the wait got WAIT_OBJECT_0 at once, the read not done.
        let server_pid = crate::win32::tid::next_id();
        let client_pid = crate::win32::tid::next_id();
        let (server, mut sm) = crate::win32::nt6::testing::x64();
        server.shared.borrow_mut().pid = server_pid;
        let (client, mut cm) = crate::win32::nt6::testing::x64();
        client.shared.borrow_mut().pid = client_pid;
        let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
        let name: Vec<u8> = "\\\\.\\pipe\\otw-test-281\0".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        sm.write_bytes(0x100, &name).unwrap();
        let open_mode = 3 | 0x8_0000 | 0x4000_0000;
        let pipe = wide(call(&server, &mut sm, "CreateNamedPipeW", &[0x100, open_mode, 0, 1, 65536, 65536, 0, 0])) as u32;
        let end = wide(call(&server, &mut sm, "CreateFileW", &[0x100, 0xC000_0000, 0, 0, 3, 0x4000_0000, 0])) as u32;
        let process = crate::win32::sync::open_process(&server, client_pid);
        assert_eq!(wide(call(&server, &mut sm, "DuplicateHandle", &[u64::MAX, end as u64, process as u64, 0x200, 0, 0, 2])), 1);
        let passed = sm.read_u32(0x200).unwrap();
        // The client's read, with an event in its OVERLAPPED, waits.
        let event = crate::win32::sync::dispatch(&client, &mut cm, "CreateEventW", &[0, 1, 0, 0]).unwrap().value as u32;
        let overlapped = 0x300;
        cm.write_u64(overlapped + 24, event as u64).unwrap();
        assert_eq!(wide(call(&client, &mut cm, "ReadFile", &[passed as u64, 0x400, 64, 0, overlapped as u64])), 0);
        assert_eq!(client.shared.borrow().last_error, ERROR_IO_PENDING);
        // The server writes 50 ms later.
        let at = std::time::Instant::now() + std::time::Duration::from_millis(50);
        let server_memory = core::cell::RefCell::new(sm);
        let meanwhile = move || {
            if std::time::Instant::now() >= at && server_memory.borrow_mut().read_u32(0x510) != Some(5) {
                let mut sm = server_memory.borrow_mut();
                sm.write_bytes(0x500, b"hello").unwrap();
                assert_eq!(wide(call(&server, &mut *sm, "WriteFile", &[pipe as u64, 0x500, 5, 0x510, 0x600])), 1);
            }
        };
        let mut lone = Lone { memory: cm, meanwhile: Box::new(meanwhile) };
        let start = std::time::Instant::now();
        assert_eq!(crate::win32::sync::dispatch(&client, &mut lone, "WaitForSingleObject", &[event, u32::MAX]).unwrap().value, 0);
        assert!(start.elapsed() >= std::time::Duration::from_millis(50), "it succeeded at once, the read not done");
        assert_eq!(lone.memory.read_u64(overlapped), Some(STATUS_SUCCESS));
        assert_eq!(lone.memory.read_bytes(0x400, 5).unwrap(), b"hello");
    }

    #[test]
    fn another_process_connecting_sets_the_event_of_an_overlapped_connect() {
        // #35: Qt's QLocalServer (NotepadNext's single-instance server)
        // waits for clients with ConnectNamedPipe, overlapped, on a manual
        // event a thread-pool wait watches. A second NotepadNext opened the
        // pipe, the connect completed, and the event stayed unset: it was
        // handle 0x20d, and the low bit of an OVERLAPPED's hEvent means "no
        // completion packet", so 0x20c was set instead. Kernel object
        // handles are multiples of 4 now, as Windows' are.
        let server_pid = crate::win32::tid::next_id();
        let client_pid = crate::win32::tid::next_id();
        let (server, mut sm) = crate::win32::nt6::testing::x64();
        server.shared.borrow_mut().pid = server_pid;
        let (client, mut cm) = crate::win32::nt6::testing::x64();
        client.shared.borrow_mut().pid = client_pid;
        let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
        // Something else of the process took an odd number first.
        let odd = server.shared.borrow_mut().alloc_handle() | 1;
        server.shared.borrow_mut().next_handle = odd;
        server.shared.borrow_mut().kernel_handles.reserve_through(odd);
        let event = crate::win32::sync::dispatch(&server, &mut sm, "CreateEventW", &[0, 1, 0, 0]).unwrap().value as u32;
        assert_eq!(event & 3, 0, "{event:#x}: its low bits are the program's");
        let name: Vec<u8> = "\\\\.\\pipe\\otw-test-35\0".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        sm.write_bytes(0x100, &name).unwrap();
        cm.write_bytes(0x100, &name).unwrap();
        let open_mode = 3 | 0x4000_0000;
        let pipe = wide(call(&server, &mut sm, "CreateNamedPipeW", &[0x100, open_mode, 0, 255, 0, 0, 3000, 0])) as u32;
        let overlapped = 0x300;
        sm.write_u64(overlapped + 24, event as u64).unwrap();
        assert_eq!(wide(call(&server, &mut sm, "ConnectNamedPipe", &[pipe as u64, overlapped as u64])), 0);
        assert_eq!(server.shared.borrow().last_error, ERROR_IO_PENDING);
        let signalled = |sm: &mut dyn GuestMemory| crate::win32::sync::dispatch(&server, sm, "WaitForSingleObject", &[event, 0]).unwrap().value == 0;
        assert!(!signalled(&mut sm));
        // The second copy opens the pipe.
        let end = wide(call(&client, &mut cm, "CreateFileW", &[0x100, 0xC000_0000, 0, 0, 3, 0x4000_0000, 0])) as u32;
        assert_ne!(end, u32::MAX);
        // The server's threads look: the connect is done, its event set.
        assert!(poll(&server, &mut sm));
        assert_eq!(sm.read_u64(overlapped), Some(STATUS_SUCCESS));
        assert!(signalled(&mut sm), "the event of the connect is set");
        assert_eq!(wide(call(&server, &mut sm, "GetOverlappedResult", &[pipe as u64, overlapped as u64, 0x380, 0])), 1);
        // What the client writes, the server reads.
        cm.write_bytes(0x500, b"init").unwrap();
        assert_eq!(wide(call(&client, &mut cm, "WriteFile", &[end as u64, 0x500, 4, 0x510, 0])), 1);
        assert_eq!(wide(call(&server, &mut sm, "ReadFile", &[pipe as u64, 0x600, 16, 0x610, 0])), 1);
        assert_eq!(sm.read_bytes(0x600, 4).unwrap(), b"init");
    }

    /// A process that is ending (its first thread called ExitProcess)
    /// on the bare-metal kernel: its threads cannot come off the CPU, and
    /// every wait returns at once. Looked at more than `limit` times, the
    /// call went round for good (it held the process's lock all along).
    struct Ending {
        memory: crate::win32::nt6::testing::Sparse,
        looks: std::cell::Cell<u32>,
        limit: u32,
    }

    impl GuestMemory for Ending {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.memory.ptr_size()
        }
        fn stopping(&self) -> bool {
            self.looks.set(self.looks.get() + 1);
            assert!(self.looks.get() < self.limit, "the call never left its loop while the process ended");
            true
        }
    }

    #[test]
    fn a_blocking_pipe_call_ends_when_its_process_does() {
        // #472: ILSpy's single-instance server waits in a blocking
        // ConnectNamedPipe on a thread of its own. After Alt+F4 the first
        // thread ends the process; the call naps (Sleep(1)) until a client
        // comes, each nap returning at once without giving the lock up,
        // so it went round for good holding it, and the process never
        // ended. A blocking ReadFile and a GetOverlappedResult that waits
        // nap so too: each gives up once the process ends.
        let server_pid = crate::win32::tid::next_id();
        let (server, sm) = crate::win32::nt6::testing::x64();
        server.shared.borrow_mut().pid = server_pid;
        let mut memory = Ending { memory: sm, looks: std::cell::Cell::new(0), limit: u32::MAX };
        let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
        let name: Vec<u8> = "\\\\.\\pipe\\otw-test-472\0".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        memory.write_bytes(0x100, &name).unwrap();
        // Blocking (no FILE_FLAG_OVERLAPPED).
        let pipe = wide(call(&server, &mut memory, "CreateNamedPipeW", &[0x100, 3, 0, 255, 0, 0, 3000, 0])) as u32;
        assert_ne!(pipe, u32::MAX);
        memory.limit = 1000;
        assert_eq!(wide(call(&server, &mut memory, "ConnectNamedPipe", &[pipe as u64, 0])), 0, "the connect gave up");
        assert_eq!(server.shared.borrow().last_error, ERROR_OPERATION_ABORTED);
        memory.looks.set(0);
        assert_eq!(wide(call(&server, &mut memory, "ReadFile", &[pipe as u64, 0x600, 16, 0x610, 0])), 0, "the read gave up");
        assert_eq!(server.shared.borrow().last_error, ERROR_OPERATION_ABORTED);
        // An overlapped connect, waited for.
        memory.limit = u32::MAX;
        let overlapped_pipe = wide(call(&server, &mut memory, "CreateNamedPipeW", &[0x100, 3 | 0x4000_0000, 0, 255, 0, 0, 3000, 0])) as u32;
        assert_eq!(wide(call(&server, &mut memory, "ConnectNamedPipe", &[overlapped_pipe as u64, 0x300])), 0);
        assert_eq!(server.shared.borrow().last_error, ERROR_IO_PENDING);
        memory.looks.set(0);
        memory.limit = 1000;
        assert_eq!(wide(call(&server, &mut memory, "GetOverlappedResult", &[overlapped_pipe as u64, 0x300, 0x380, 1])), 0, "the wait gave up");
        assert_eq!(server.shared.borrow().last_error, ERROR_OPERATION_ABORTED);
    }

    /// Memory of a thread that can come off the CPU (another runs under
    /// it).
    struct Switching(crate::win32::nt6::testing::Sparse);

    impl GuestMemory for Switching {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.0.ptr_size()
        }
        fn current_thread(&self) -> u32 {
            7
        }
        fn suspend_thread(&mut self) -> bool {
            true
        }
    }

    #[test]
    fn a_thread_waiting_for_an_overlapped_connect_comes_off_the_cpu() {
        // #482: LibreOffice's pipe thread starts an overlapped
        // ConnectNamedPipe, then waits in GetOverlappedResult(.., TRUE)
        // for a second copy of LibreOffice to connect. The call napped in
        // a loop of its own, keeping the CPU, and the main thread never
        // ran again. It comes off the CPU, to be made again.
        let server_pid = crate::win32::tid::next_id();
        let (server, sm) = crate::win32::nt6::testing::x64();
        server.shared.borrow_mut().pid = server_pid;
        let mut memory = Switching(sm);
        let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
        let name: Vec<u8> = "\\\\.\\pipe\\otw-test-482\0".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        memory.write_bytes(0x100, &name).unwrap();
        let pipe = wide(call(&server, &mut memory, "CreateNamedPipeW", &[0x100, 3 | 0x4000_0000, 0, 255, 0, 0, 3000, 0])) as u32;
        assert_ne!(pipe, u32::MAX);
        assert_eq!(wide(call(&server, &mut memory, "ConnectNamedPipe", &[pipe as u64, 0x300])), 0);
        assert_eq!(server.shared.borrow().last_error, ERROR_IO_PENDING);
        assert_eq!(wide(call(&server, &mut memory, "GetOverlappedResult", &[pipe as u64, 0x300, 0x380, 1])), 0);
        assert!(server.shared.borrow().sync.waits.contains_key(&7), "the thread came off the CPU, to wait a while");
    }

    #[test]
    fn get_overlapped_result_reads_the_overlapped_of_any_handle() {
        // #482: LibreOffice's pipe thread was waiting in
        // GetOverlappedResult when its pipe was closed; the call, made
        // again, found no pipe and the process failed ("API dispatch
        // failed"). A handle that is no pipe end has what its OVERLAPPED
        // says; I/O under way on it will not complete.
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
        let (internal, high, _) = overlapped_fields(&m, 0x300);
        m.write_ptr(internal, STATUS_SUCCESS).unwrap();
        m.write_ptr(high, 12).unwrap();
        assert_eq!(wide(call(&ctx, &mut m, "GetOverlappedResult", &[0x1234, 0x300, 0x380, 1])), 1);
        assert_eq!(m.read_u32(0x380), Some(12));
        m.write_ptr(internal, STATUS_END_OF_FILE).unwrap();
        assert_eq!(wide(call(&ctx, &mut m, "GetOverlappedResult", &[0x1234, 0x300, 0x380, 1])), 0);
        assert_eq!(ctx.shared.borrow().last_error, ERROR_HANDLE_EOF);
        m.write_ptr(internal, STATUS_PENDING).unwrap();
        assert_eq!(wide(call(&ctx, &mut m, "GetOverlappedResult", &[0x1234, 0x300, 0x380, 0])), 0);
        assert_eq!(ctx.shared.borrow().last_error, ERROR_IO_INCOMPLETE);
        assert_eq!(wide(call(&ctx, &mut m, "GetOverlappedResult", &[0x1234, 0x300, 0x380, 1])), 0, "no waiting for good");
        assert_eq!(ctx.shared.borrow().last_error, ERROR_OPERATION_ABORTED);
    }

    #[test]
    fn what_a_client_wrote_before_it_left_is_read_by_a_server_that_looks_later() {
        // #446: a second NotepadNext that runs while the first is still
        // drawing its window connects, writes its first frame, waits
        // 100 ms for an answer and leaves. The first copy's server looks
        // only when its event loop runs: as on Windows, the connection is
        // there, the frame can be read, the answer finds nobody
        // (ERROR_NO_DATA) and the next read sees the pipe broken.
        let server_pid = crate::win32::tid::next_id();
        let client_pid = crate::win32::tid::next_id();
        let (server, mut sm) = crate::win32::nt6::testing::x64();
        server.shared.borrow_mut().pid = server_pid;
        let (client, mut cm) = crate::win32::nt6::testing::x64();
        client.shared.borrow_mut().pid = client_pid;
        let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
        let event = crate::win32::sync::dispatch(&server, &mut sm, "CreateEventW", &[0, 1, 0, 0]).unwrap().value as u32;
        let name: Vec<u8> = "\\\\.\\pipe\\otw-test-446\0".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        sm.write_bytes(0x100, &name).unwrap();
        cm.write_bytes(0x100, &name).unwrap();
        let pipe = wide(call(&server, &mut sm, "CreateNamedPipeW", &[0x100, 3 | 0x4000_0000, 0, 255, 0, 0, 3000, 0])) as u32;
        let overlapped = 0x300;
        sm.write_u64(overlapped + 24, event as u64).unwrap();
        assert_eq!(wide(call(&server, &mut sm, "ConnectNamedPipe", &[pipe as u64, overlapped as u64])), 0);
        assert_eq!(server.shared.borrow().last_error, ERROR_IO_PENDING);
        // The client comes, writes and goes before the server looks.
        let end = wide(call(&client, &mut cm, "CreateFileW", &[0x100, 0xC000_0000, 0, 0, 3, 0x4000_0000, 0])) as u32;
        assert_ne!(end, u32::MAX);
        cm.write_bytes(0x500, b"\x07\0\0\0\0\0\0\0init!!!").unwrap();
        assert_eq!(wide(call(&client, &mut cm, "WriteFile", &[end as u64, 0x500, 15, 0x510, 0])), 1);
        assert!(call(&client, &mut cm, "CloseHandle", &[end as u64]).is_some());
        // The server's event loop runs: the connection is there...
        assert_eq!(wide(call(&server, &mut sm, "GetOverlappedResult", &[pipe as u64, overlapped as u64, 0x380, 0])), 1);
        assert_eq!(crate::win32::sync::dispatch(&server, &mut sm, "WaitForSingleObject", &[event, 0]).unwrap().value, 0);
        // ...with all the client wrote.
        let read = 0x340;
        assert_eq!(wide(call(&server, &mut sm, "ReadFile", &[pipe as u64, 0x600, 0x1000, 0x610, read])), 1);
        assert_eq!(sm.read_u32(0x610), Some(15));
        assert_eq!(sm.read_bytes(0x600, 15).unwrap(), b"\x07\0\0\0\0\0\0\0init!!!");
        // Its answer finds nobody; then the pipe is broken.
        sm.write_bytes(0x700, b"\x01").unwrap();
        assert_eq!(wide(call(&server, &mut sm, "WriteFile", &[pipe as u64, 0x700, 1, 0x710, 0])), 0);
        assert_eq!(server.shared.borrow().last_error, ERROR_NO_DATA);
        assert_eq!(wide(call(&server, &mut sm, "ReadFile", &[pipe as u64, 0x600, 0x1000, 0x610, read])), 0);
        assert_eq!(server.shared.borrow().last_error, ERROR_BROKEN_PIPE);
        assert!(call(&server, &mut sm, "CloseHandle", &[pipe as u64]).is_some());
    }

    #[test]
    fn a_read_that_waits_unsets_the_event_a_read_done_at_once_set() {
        // #35: Qt's pipe reader reads what is there with an overlapped
        // ReadFile that completes at once (its event set), then starts one
        // that waits, on the same OVERLAPPED. Windows unsets the event as
        // an operation starts; OTW left it set, the reader's thread-pool
        // wait fired, GetOverlappedResult said ERROR_IO_INCOMPLETE and Qt
        // took the pipe for broken.
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
        assert_eq!(wide(call(&ctx, &mut m, "CreatePipe", &[0x100, 0x108, 0, 0])), 1);
        let (read, write) = (m.read_u32(0x100).unwrap(), m.read_u32(0x108).unwrap());
        let event = crate::win32::sync::dispatch(&ctx, &mut m, "CreateEventW", &[0, 0, 0, 0]).unwrap().value as u32;
        let signalled = |m: &mut dyn GuestMemory| crate::win32::sync::dispatch(&ctx, m, "WaitForSingleObject", &[event, 0]).unwrap().value == 0;
        let overlapped = 0x300;
        m.write_u64(overlapped + 24, event as u64).unwrap();
        m.write_bytes(0x500, b"header!!").unwrap();
        assert_eq!(wide(call(&ctx, &mut m, "WriteFile", &[write as u64, 0x500, 8, 0x510, 0])), 1);
        // Done at once: its event is set (and nobody takes it).
        assert_eq!(wide(call(&ctx, &mut m, "ReadFile", &[read as u64, 0x600, 0x1000, 0x610, overlapped as u64])), 1);
        // The next waits: the event is unset until data comes.
        assert_eq!(wide(call(&ctx, &mut m, "ReadFile", &[read as u64, 0x600, 0x1000, 0x610, overlapped as u64])), 0);
        assert_eq!(ctx.shared.borrow().last_error, ERROR_IO_PENDING);
        assert!(!signalled(&mut m), "the event of the read that waits is unset");
        m.write_bytes(0x500, b"body").unwrap();
        assert_eq!(wide(call(&ctx, &mut m, "WriteFile", &[write as u64, 0x500, 4, 0x510, 0])), 1);
        assert!(poll(&ctx, &mut m));
        assert!(signalled(&mut m));
        assert_eq!(m.read_bytes(0x600, 4).unwrap(), b"body");
    }

    #[test]
    fn an_overlapped_event_with_its_low_bit_set_is_set_without_a_packet() {
        // The other half of the rule: a program that sets bit 0 of hEvent
        // still gets its event (the handle without the bit) set.
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let event = crate::win32::sync::dispatch(&ctx, &mut m, "CreateEventW", &[0, 1, 0, 0]).unwrap().value as u32;
        let overlapped = 0x300;
        m.write_u64(overlapped + 24, (event | 1) as u64).unwrap();
        complete(&ctx, &mut m, 0x1234, overlapped, STATUS_SUCCESS, 0, true);
        assert_eq!(crate::win32::sync::dispatch(&ctx, &mut m, "WaitForSingleObject", &[event, 0]).unwrap().value, 0);
    }

    #[test]
    fn waiting_for_a_pipe_by_its_ansi_name() {
        // Firefox's background tasks (firefox.exe --backgroundtask, run by
        // its installer) look for their remote server with
        // WaitNamedPipeA: none listens, so none is there.
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let _ = memory.write_bytes(0x100, b"\\\\.\\pipe\\otw-test-nobody-listens\0");
        let outcome = call(&ctx, &mut memory, "WaitNamedPipeA", &[0x100, 1000]).unwrap();
        assert_eq!(outcome.wide.unwrap_or(outcome.value as u64), 0);
        assert_eq!(ctx.shared.borrow().last_error, ERROR_FILE_NOT_FOUND);
        // Not a pipe name at all.
        let _ = memory.write_bytes(0x200, b"C:\\file\0");
        let outcome = call(&ctx, &mut memory, "WaitNamedPipeA", &[0x200, 0]).unwrap();
        assert_eq!(outcome.wide.unwrap_or(outcome.value as u64), 0);
    }

    /// A process of its own (`pid`, 32-bit if `narrow`) on a thread of
    /// its own, doing what others ask of its memory (`remote`) until the
    /// flag is set, as a process created suspended does.
    fn serving_process(pid: u32, narrow: bool) -> (std::sync::Arc<std::sync::atomic::AtomicBool>, std::thread::JoinHandle<()>) {
        use std::sync::atomic::{AtomicBool, Ordering};
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (ready, started) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().pid = pid;
            ctx.shared.borrow_mut().x64 = !narrow;
            let mut m = Views { narrow, ..Views::default() };
            crate::win32::remote::open(pid);
            let _ = ready.send(());
            while !flag.load(Ordering::Relaxed) {
                crate::win32::remote::serve(&ctx, &mut m);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            crate::win32::remote::close(pid);
        });
        started.recv().unwrap();
        (stop, thread)
    }

    fn stop_serving(process: (std::sync::Arc<std::sync::atomic::AtomicBool>, std::thread::JoinHandle<()>)) {
        process.0.store(true, std::sync::atomic::Ordering::Relaxed);
        process.1.join().unwrap();
    }

    #[test]
    fn nt_map_view_of_section_maps_the_view_in_another_process() {
        // Firefox's launcher (#208): a 64 KiB SEC_RESERVE section mapped
        // here to write its trampolines, and in the browser process it
        // started suspended to run them (NtMapViewOfSection with the
        // child's handle, ViewUnmap, PAGE_EXECUTE_READ).
        let launcher_pid = crate::win32::tid::next_id();
        let browser_pid = crate::win32::tid::next_id();
        let browser = serving_process(browser_pid, false);
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().pid = launcher_pid;
        ctx.shared.borrow_mut().x64 = true;
        let mut m = Views::default();
        let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
        let section = wide(call(&ctx, &mut m, "CreateFileMappingW", &[u64::MAX, 0, 0x0400_0040, 0, 0x1_0000, 0]));
        assert_ne!(section, 0);
        let mine = wide(call(&ctx, &mut m, "MapViewOfFile", &[section, 2, 0, 0, 0])) as u32;
        assert_ne!(mine, 0);
        m.write_bytes(mine + 0x10, b"trampoline").unwrap();
        let process = crate::win32::sync::open_process(&ctx, browser_pid) as u64;
        let (base, offset, size) = (0x300u32, 0x308u32, 0x310u32);
        m.write_bytes(base, &[0; 24]).unwrap();
        let nt = |ctx: &ApiContext, m: &mut Views, name: &str, args: &[u64]| wide(crate::win32::nt::call(ctx, m, name, args)) as u32;
        let status = nt(&ctx, &mut m, "NtMapViewOfSection", &[section, process, base as u64, 0, 0, offset as u64, size as u64, 2, 0, 0x20]);
        assert_eq!(status, 0);
        let view = m.read_u64(base).unwrap();
        assert_ne!(view, 0);
        assert_eq!(m.read_u64(size).unwrap(), 0x1_0000, "the whole section");
        // The same memory: what the launcher wrote, the browser reads, and
        // the other way round.
        assert_eq!(nt(&ctx, &mut m, "NtReadVirtualMemory", &[process, view + 0x10, 0x400, 10, 0]), 0);
        assert_eq!(m.read_bytes(0x400, 10).unwrap(), b"trampoline");
        m.write_bytes(0x500, b"hook").unwrap();
        assert_eq!(nt(&ctx, &mut m, "NtWriteVirtualMemory", &[process, view + 0x40, 0x500, 4, 0]), 0);
        assert_eq!(m.read_bytes(mine + 0x40, 4).unwrap(), b"hook");
        // The handle the browser was given for the mapping is gone again.
        assert!(!kobj::with(|k| k.handles_of(browser_pid).into_iter().any(|h| matches!(k.get(browser_pid, h), Some(Object::ReservedSection { .. })))));
        // Unmapped there; a second time, there is no such view.
        assert_eq!(nt(&ctx, &mut m, "NtUnmapViewOfSection", &[process, view]), 0);
        assert_eq!(nt(&ctx, &mut m, "NtUnmapViewOfSection", &[process, view]), 0xC000_0019);
        // A handle that names no process.
        assert_eq!(nt(&ctx, &mut m, "NtMapViewOfSection", &[section, 0x1234, base as u64, 0, 0, 0, 0, 2, 0, 0x20]), 0xC000_0008);
        stop_serving(browser);
        // The launcher's own view is still there.
        assert_eq!(m.read_bytes(mine + 0x10, 10).unwrap(), b"trampoline");
    }

    #[test]
    fn map_view_of_file_numa2_from_a_32_bit_launcher_maps_in_the_other_process() {
        // mozglue's out-of-process interceptor takes KERNELBASE's
        // MapViewOfFileNuma2 when it is there (#208). From 32-bit code
        // the offset (a ULONG64) takes two stack slots: nine in all.
        let launcher_pid = crate::win32::tid::next_id();
        let browser_pid = crate::win32::tid::next_id();
        let browser = serving_process(browser_pid, true);
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().pid = launcher_pid;
        let mut m = Views { narrow: true, ..Views::default() };
        let call32 = |m: &mut Views, dll: &str, name: &str, args: &[u32]| {
            use crate::kernel::syscall::{Args, SystemCalls};
            let import = crate::kernel::pe::ImportName::ByName(name.into());
            assert_eq!(SystemCalls::arg_count(&ctx, dll, &import), Some(args.len()), "{name}'s slots");
            let outcome = SystemCalls::call(&ctx, m, dll, &import, &Args::narrow(args), 0).unwrap();
            assert_eq!(outcome.arg_count, args.len(), "{name} removes its slots");
            outcome.value
        };
        let section = call32(&mut m, "kernel32.dll", "CreateFileMappingW", &[u32::MAX, 0, 0x0400_0040, 0, 0x2_0000, 0]);
        assert_ne!(section, 0);
        let mine = call32(&mut m, "kernel32.dll", "MapViewOfFile", &[section, 2, 0, 0, 0]);
        m.write_bytes(mine + 0x1_0000, b"second piece").unwrap();
        let process = crate::win32::sync::open_process(&ctx, browser_pid);
        // (section, process, offset low, offset high, base, size, type,
        // protection, node): the second 64 KiB of the section.
        let view = call32(&mut m, "KERNELBASE.dll", "MapViewOfFileNuma2", &[section, process, 0x1_0000, 0, 0, 0x1_0000, 0, 0x20, u32::MAX]);
        assert_ne!(view, 0, "error {}", ctx.shared.borrow().last_error);
        assert_eq!(view % 0x1_0000, 0);
        assert_eq!(call32(&mut m, "kernel32.dll", "ReadProcessMemory", &[process, view, 0x600, 12, 0]), 1);
        assert_eq!(m.read_bytes(0x600, 12).unwrap(), b"second piece");
        // UnmapViewOfFile2(process, base, flags).
        assert_eq!(call32(&mut m, "KERNELBASE.dll", "UnmapViewOfFile2", &[process, view, 0]), 1);
        assert_eq!(call32(&mut m, "KERNELBASE.dll", "UnmapViewOfFile2", &[process, view, 0]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 487);
        stop_serving(browser);
    }

    #[test]
    fn map_view_of_file_numa2_maps_here_for_the_current_process() {
        // A 64-bit caller, the current-process pseudo handle: the view is
        // the caller's own, unmapped again with UnmapViewOfFile2.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut m = Views::default();
        let wide = |outcome: Option<ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
        assert_eq!(crate::win32::x64::arg_count(&ctx, "KERNELBASE.dll", &crate::kernel::pe::ImportName::ByName("MapViewOfFileNuma2".into())), Some(8));
        let section = wide(call(&ctx, &mut m, "CreateFileMappingW", &[u64::MAX, 0, 4, 0, 0x1000, 0]));
        let view = wide(crate::win32::nt::call(&ctx, &mut m, "MapViewOfFileNuma2", &[section, u64::MAX, 0, 0, 0, 0, 4, u64::from(u32::MAX)]));
        assert_ne!(view, 0);
        let again = wide(call(&ctx, &mut m, "MapViewOfFile", &[section, 6, 0, 0, 0]));
        m.write_bytes(view as u32, b"here").unwrap();
        assert_eq!(m.read_bytes(again as u32, 4).unwrap(), b"here");
        assert_eq!(wide(crate::win32::nt::call(&ctx, &mut m, "UnmapViewOfFile2", &[u64::MAX, view, 0])), 1);
        assert!(!m.views.contains_key(&(view as u32)));
        // Not a section that processes share: ERROR_INVALID_HANDLE, NULL.
        let other = crate::win32::sync::open_process(&ctx, crate::win32::tid::next_id()) as u64;
        assert_eq!(wide(crate::win32::nt::call(&ctx, &mut m, "MapViewOfFileNuma2", &[0x4242, other, 0, 0, 0, 0, 4, 0])), 0);
        assert_eq!(ctx.shared.borrow().last_error, 6);
    }

    #[test]
    fn kernelbase_has_map_view_of_file_numa2_and_kernel32_does_not() {
        // mozglue looks for MapViewOfFileNuma2 and UnmapViewOfFile2 in
        // KERNELBASE (#208); Windows' KERNEL32 does not export them.
        for name in ["MapViewOfFileNuma2", "UnmapViewOfFile2"] {
            assert!(crate::win32::kernel32::exports("KERNELBASE.dll", name));
            assert!(!crate::win32::kernel32::exports("KERNEL32.dll", name));
        }
    }
}
