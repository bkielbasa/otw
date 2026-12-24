//! I/O completion routines (#1530): ReadFileEx and WriteFileEx, and the
//! WinSock calls given an lpCompletionRoutine (`otw-win32-net`'s
//! `winsock::routines`), as `bind1246.c apc1530` saw them on Windows
//! Server 2025 and 2022, 64-bit and 32-bit alike (but where noted):
//!
//! - When the operation ends its routine is queued to the thread that
//!   started it, as a user APC (`apc`): it runs in that thread's next
//!   alertable wait (SleepEx, WaitForSingleObjectEx,
//!   WaitForMultipleObjectsEx, MsgWaitForMultipleObjectsEx with
//!   MWMO_ALERTABLE, WSAWaitForMultipleEvents with fAlertable,
//!   SignalObjectAndWait), which returns WAIT_IO_COMPLETION, also when the
//!   object it waits for is signalled already; never in a wait that is not
//!   alertable. One done in the call is queued too. The routines are
//!   called in the order their operations ended, a QueueUserAPC call
//!   between them in its turn.
//! - ReadFileEx's and WriteFileEx's routine gets (dwErrorCode,
//!   dwNumberOfBytesTransfered, lpOverlapped): the Win32 error of the
//!   operation's NTSTATUS (995 cancelled, 38 the end of a file, 109 a
//!   broken pipe, 64 a reset socket); WinSock's gets (dwError,
//!   cbTransferred, lpOverlapped, dwFlags): the WinSock error
//!   (WSAGetOverlappedResult's: 995, WSAECONNRESET, WSAECONNABORTED,
//!   WSAEMSGSIZE), dwFlags 0. The OVERLAPPED says the end (Internal,
//!   InternalHigh) by then.
//! - Its hEvent is the program's: neither unset by the call nor set at
//!   the end.
//! - ReadFileEx and WriteFileEx answer TRUE for an operation done in the
//!   call, one that pends and a read at the end of a file (its routine
//!   gets 38), the last error left as it was; FALSE with the error for
//!   one that fails at once (a broken pipe, a reset socket), no routine.
//!   Of an anonymous pipe's read end: TRUE, the routine never called.
//! - A thread that ends first never calls its routines: its operations
//!   still under way are cancelled (Internal STATUS_CANCELLED, the data
//!   left for the next read), those that ended are forgotten.
//!
//! - While a ReadFileEx or WriteFileEx is under way its OVERLAPPED is as
//!   the program left it: Internal, InternalHigh and hEvent (0x1111,
//!   0x2222, 0x3330 in `pipe1518.c x-ex-*`, #1584); at its end, before
//!   the routine runs, Internal and InternalHigh say it (0 and the bytes,
//!   STATUS_CANCELLED, STATUS_PIPE_BROKEN), hEvent still untouched.
//!
//! An operation is watched here until its OVERLAPPED's Internal leaves
//! STATUS_PENDING, which every call of the program and every round of a
//! wait looks at ([`look`]). ReadFileEx and WriteFileEx run on an
//! OVERLAPPED of OTW's own (`Watched::shadow`, the program's offsets, no
//! event), copied into the program's at the end; a WinSock call's hEvent
//! is kept aside (the field 0), so that what ends it sets no event, and
//! put back before its routine is queued.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const STATUS_PENDING: u64 = 0x103;
const ERROR_IO_PENDING: u32 = 997;
const ERROR_HANDLE_EOF: u32 = 38;
const ERROR_INVALID_PARAMETER: u32 = 87;

/// What a routine is given.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// ReadFileEx's and WriteFileEx's: (Win32 error, bytes, OVERLAPPED).
    File,
    /// WinSock's: (the WinSock error of the status, bytes, OVERLAPPED, 0).
    Socket(fn(u64) -> u32),
}

/// An operation with a completion routine under way.
#[derive(Clone, Copy, Debug)]
struct Watched {
    thread: u32,
    routine: u64,
    handle: u32,
    /// The program's, whole: a 64-bit program's may be above 4 GiB
    /// (#1979).
    overlapped: u64,
    /// Its hEvent, kept aside.
    event: u64,
    kind: Kind,
    /// Its thread ended: cancelled if under way, never called.
    orphaned: bool,
    /// The OVERLAPPED of OTW's the operation runs on (ReadFileEx's and
    /// WriteFileEx's), copied into the program's when it ends.
    shadow: Option<u32>,
}

/// The process's operations with routines under way.
#[derive(Default)]
pub struct IoRoutines(Vec<Watched>);

pub fn arg_count(name: &str) -> Option<usize> {
    matches!(name, "ReadFileEx" | "WriteFileEx").then_some(5)
}

/// The hEvent field of an OVERLAPPED.
fn event_field(memory: &dyn GuestMemory, overlapped: u64) -> u64 {
    overlapped + 2 * u64::from(memory.ptr_size()) + 8
}

/// Keep `overlapped`'s hEvent aside (the field 0) while an operation with
/// a routine runs: its value.
pub fn hide_event(memory: &mut dyn GuestMemory, overlapped: u64) -> u64 {
    let at = event_field(memory, overlapped);
    let event = memory.read_ptr_at(at).unwrap_or(0);
    if event != 0 {
        let _ = memory.write_ptr_at(at, 0);
    }
    event
}

/// Put back the hEvent [`hide_event`] kept aside.
pub fn show_event(memory: &mut dyn GuestMemory, overlapped: u64, event: u64) {
    if event != 0 {
        let at = event_field(memory, overlapped);
        let _ = memory.write_ptr_at(at, event);
    }
}

/// An operation of `handle` with `routine` was started by the running
/// thread (done in the call or under way): its routine is queued when its
/// OVERLAPPED says it ended, `now` if it has (else at the next [`look`],
/// after what ends meanwhile: a datagram's send, which Windows ends after
/// the receive it fed, #1530).
#[allow(clippy::too_many_arguments)]
pub fn watch(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, overlapped: impl Into<u64>, routine: u64, event: u64, kind: Kind, now: bool) {
    let overlapped = overlapped.into();
    let thread = memory.current_thread();
    ctx.shared.borrow_mut().ext.get_mut::<IoRoutines>().0.push(Watched { thread, routine, handle, overlapped, event, kind, orphaned: false, shadow: None });
    if now {
        look(ctx, memory);
    }
}

/// Whether operations with routines are under way (a wait looks again
/// soon).
pub fn busy(ctx: &ApiContext) -> bool {
    ctx.shared.borrow().ext.find::<IoRoutines>().is_some_and(|routines| !routines.0.is_empty())
}

/// The Win32 error a file's or a pipe's routine gets for `status`.
fn win32_error(status: u64) -> u32 {
    match status {
        0 => 0,
        0xC000_0120 => 995,       // STATUS_CANCELLED
        0xC000_0011 => 38,        // STATUS_END_OF_FILE
        0xC000_0054 => 33,        // STATUS_FILE_LOCK_CONFLICT: ERROR_LOCK_VIOLATION
        0xC000_014B => 109,       // STATUS_PIPE_BROKEN
        status => crate::win32::ipc::socket_error(status).unwrap_or(31),
    }
}

/// The operations whose OVERLAPPED says they ended get their routines
/// queued to their threads; those of a thread that ended are cancelled
/// and forgotten.
pub fn look(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    if !busy(ctx) {
        return;
    }
    // (Taken out: cancelling one makes calls that look again.)
    let watched = std::mem::take(&mut ctx.shared.borrow_mut().ext.get_mut::<IoRoutines>().0);
    let size = memory.ptr_size();
    let mut under_way = Vec::new();
    for op in watched {
        let runs_on = op.shadow.map_or(op.overlapped, u64::from);
        let status = memory.read_ptr_at(runs_on).unwrap_or(0);
        if op.orphaned {
            if status == STATUS_PENDING {
                cancel(ctx, memory, op.handle, runs_on);
            }
            if let Some(shadow) = op.shadow {
                end_shadow(ctx, memory, shadow, op.overlapped);
            }
            crate::win32::kernel32::quiet_event(ctx, op.overlapped, false);
            show_event(memory, op.overlapped, op.event);
            continue;
        }
        if status == STATUS_PENDING {
            under_way.push(op);
            continue;
        }
        if let Some(shadow) = op.shadow {
            end_shadow(ctx, memory, shadow, op.overlapped);
        }
        crate::win32::kernel32::quiet_event(ctx, op.overlapped, false);
        let bytes = memory.read_ptr_at(op.overlapped + u64::from(size)).unwrap_or(0) as u32;
        show_event(memory, op.overlapped, op.event);
        // (The routine is handed the program's OVERLAPPED whole.)
        let args: Vec<u64> = match op.kind {
            Kind::File => vec![u64::from(win32_error(status)), u64::from(bytes), op.overlapped],
            Kind::Socket(error_of) => vec![u64::from(error_of(status)), u64::from(bytes), op.overlapped, 0],
        };
        if std::env::var_os("OTW_TRACE_THREADS").is_some() {
            eprintln!("[apc] thread {}: completion routine {:#x}{args:x?} queued", op.thread, op.routine);
        }
        ctx.shared.borrow_mut().sync.apcs.queue_routine(op.thread, op.routine, &args);
        crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_APC | u64::from(op.thread));
    }
    let mut shared = ctx.shared.borrow_mut();
    let routines = &mut shared.ext.get_mut::<IoRoutines>().0;
    under_way.append(routines);
    *routines = under_way;
}

/// An operation on `shadow` is over: what it ended with goes to the
/// program's `overlapped` (Internal, InternalHigh), `shadow` freed.
fn end_shadow(ctx: &ApiContext, memory: &mut dyn GuestMemory, shadow: u32, overlapped: u64) {
    let size = memory.ptr_size();
    let (status, bytes) = (memory.read_ptr(shadow).unwrap_or(0), memory.read_ptr(shadow + size).unwrap_or(0));
    let _ = memory.write_ptr_at(overlapped, status);
    let _ = memory.write_ptr_at(overlapped + u64::from(size), bytes);
    ctx.shared.borrow_mut().heap.free(shadow);
}

/// The OVERLAPPED an operation of the program's `overlapped` (whole) runs
/// on (CancelIoEx of it, #1584): OTW's own for a ReadFileEx or WriteFileEx
/// under way, else `overlapped`.
pub fn runs_on(ctx: &ApiContext, overlapped: u64) -> u64 {
    let shared = ctx.shared.borrow();
    let Some(routines) = shared.ext.find::<IoRoutines>() else { return overlapped };
    routines.0.iter().find(|op| op.overlapped == overlapped).and_then(|op| op.shadow).map_or(overlapped, u64::from)
}

/// CancelIoEx(handle, overlapped), as the program's call goes.
fn cancel(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, overlapped: u64) {
    let import = crate::kernel::pe::ImportName::ByName("CancelIoEx".into());
    let args = if memory.ptr_size() == 8 {
        crate::kernel::syscall::Args::new(vec![u64::from(handle), overlapped], true)
    } else {
        crate::kernel::syscall::Args::narrow(&[handle, overlapped as u32])
    };
    let _ = crate::kernel::syscall::SystemCalls::call(ctx, memory, "KERNEL32.dll", &import, &args, 0);
}

/// `thread` ended: its operations under way are cancelled at the next
/// [`look`], their routines never called (the calls queued to it already
/// go with it: `apc`).
pub fn thread_ended(ctx: &ApiContext, thread: u32) {
    if let Some(routines) = ctx.shared.borrow_mut().ext.find_mut::<IoRoutines>() {
        for op in routines.0.iter_mut().filter(|op| op.thread == thread) {
            op.orphaned = true;
        }
    }
}

/// ReadFileEx/WriteFileEx(handle, buffer, length, overlapped, routine):
/// ReadFile/WriteFile of the OVERLAPPED, whichever handle it is (a file,
/// a pipe, a socket), its routine watched for.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    // The buffer and the OVERLAPPED whole: a 64-bit program's may be above
    // 4 GiB (#1979).
    let (handle, buffer, length, overlapped, routine) = (arg(0) as u32, arg(1), arg(2) as u32, arg(3), arg(4));
    if overlapped == 0 {
        // (Not measured: Windows needs one.)
        ctx.shared.borrow_mut().last_error = ERROR_INVALID_PARAMETER;
        return Some(ApiOutcome::wide(0, count));
    }
    let before = ctx.shared.borrow().last_error;
    // An anonymous pipe's read end calls no routine: the read goes on the
    // program's OVERLAPPED.
    let anonymous = crate::win32::ipc::is_pipe_read_end(ctx, handle);
    // Else it runs on an OVERLAPPED of OTW's: the program's is left as it
    // was until the end, its hEvent for good (#1584).
    let size = memory.ptr_size();
    let shadow = if anonymous { None } else { ctx.shared.borrow_mut().heap.alloc(32) };
    let runs_on = match shadow {
        Some(shadow) => {
            let offsets = memory.read_bytes_at(overlapped + 2 * u64::from(size), 8).unwrap_or_else(|| vec![0; 8]);
            let _ = memory.write_bytes(shadow, &[0; 32]);
            let _ = memory.write_bytes(shadow + 2 * size, &offsets);
            u64::from(shadow)
        }
        None => overlapped,
    };
    // (A call that fails at once leaves the OVERLAPPED as it was.)
    let fields = (memory.read_ptr_at(overlapped).unwrap_or(0), memory.read_ptr_at(overlapped + u64::from(size)).unwrap_or(0));
    let event = if shadow.is_some() { 0 } else { hide_event(memory, overlapped) };
    let plain = if name == "ReadFileEx" { "ReadFile" } else { "WriteFile" };
    let import = crate::kernel::pe::ImportName::ByName(plain.into());
    let plain_args = [u64::from(handle), buffer, u64::from(length), 0, runs_on];
    // (As the program's own call goes, to whichever handle it is.)
    let args = if memory.ptr_size() == 8 {
        crate::kernel::syscall::Args::new(plain_args.to_vec(), true)
    } else {
        crate::kernel::syscall::Args::narrow(&plain_args.map(|a| a as u32))
    };
    let outcome = crate::kernel::syscall::SystemCalls::call(ctx, memory, "KERNEL32.dll", &import, &args, 0);
    let done = outcome.is_some_and(|o| o.value != 0);
    let error = ctx.shared.borrow().last_error;
    // The end of a file is the routine's to say (38).
    if !done && error != ERROR_IO_PENDING && error != ERROR_HANDLE_EOF {
        match shadow {
            Some(shadow) => {
                ctx.shared.borrow_mut().heap.free(shadow);
            }
            None => {
                let _ = memory.write_ptr_at(overlapped, fields.0);
                let _ = memory.write_ptr_at(overlapped + u64::from(size), fields.1);
                show_event(memory, overlapped, event);
            }
        }
        return Some(ApiOutcome::wide(0, count));
    }
    ctx.shared.borrow_mut().last_error = before;
    if anonymous {
        show_event(memory, overlapped, event);
        return Some(ApiOutcome::wide(1, count));
    }
    let thread = memory.current_thread();
    let op = Watched { thread, routine, handle, overlapped, event, kind: Kind::File, orphaned: false, shadow };
    ctx.shared.borrow_mut().ext.get_mut::<IoRoutines>().0.push(op);
    look(ctx, memory);
    Some(ApiOutcome::wide(1, count))
}

#[cfg(test)]
#[path = "io_routines_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "io_routines_high_tests.rs"]
mod high_tests;
