//! A value that is no handle (#1223): a handle already closed, a value
//! never handed out, NULL. On Windows every handle call fails with
//! ERROR_INVALID_HANDLE for it (`handle1223.c`, the same on Server 2025
//! and 2022, 64-bit and 32-bit): GetFileType answers FILE_TYPE_UNKNOWN,
//! GetHandleInformation, SetHandleInformation, FlushFileBuffers,
//! DuplicateHandle and CloseHandle fail. A child's standard handle that
//! is its parent's value without the handle behind it (#1209) is one.
//!
//! OTW's objects are numbered by many tables: a value none of them has
//! and that is no stand-in OTW noted handing out is no handle ([`known`],
//! #1383), as are NULL and a handle the program closed (`sync`). The low
//! two bits of a handle are the program's ([`untag`]). Beside them the
//! measurement decided what is no file (#2594): the pseudo handles (-1
//! the process, -2 the thread) and an event, mutex, semaphore, timer,
//! keyed event, completion port, process, thread, token, job, file
//! mapping, registry key, transaction, snapshot, power request, window
//! station or desktop are FILE_TYPE_UNKNOWN with ERROR_INVALID_HANDLE
//! and cannot be flushed; SetHandleInformation of a pseudo handle is
//! ERROR_ACCESS_DENIED.
//!
//! The standard values (-10, -11, -12) stand for the standard handles,
//! and CloseHandle of one closes the handle and leaves none (`standard`,
//! #1231).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

#[allow(unused_imports)]
use crate::win32::GuestMemoryAt;
use crate::win32::{kobj, ApiContext};

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;

/// Whether `handle` is no handle of this process (see the module): NULL,
/// a handle closed, or a value OTW never handed out as a handle (#1383:
/// 0x1234, a module, a heap, a GDI or USER object). Of the values from
/// -16 up, -3 to -9 and -13 are none (`tag1383.c`: not even -4 with tag
/// bits); -1, -2 and the standard values -10 to -12 are handled apart.
pub fn is_no_handle(ctx: &ApiContext, handle: u32) -> bool {
    if handle == 0 || crate::win32::sync::was_closed(ctx, handle) {
        return true;
    }
    if handle >= 0xFFFF_FFF0 {
        return !matches!(handle as i32, -1 | -2 | -12..=-10);
    }
    !known(ctx, handle)
}

/// Whether OTW handed `handle` out to this process as a handle (#1383):
/// it names an object in one of OTW's handle tables (a synchronisation
/// object, a kernel object, a file, a file mapping, a console, an open
/// registry key or transaction, a window station or desktop, a keyed
/// event, a toolhelp snapshot), or it is a stand-in OTW noted
/// (`SharedState::stand_ins`). A handle closed may still be known: see
/// [`is_no_handle`].
pub fn known(ctx: &ApiContext, handle: u32) -> bool {
    let pid = {
        let shared = ctx.shared.borrow();
        if shared.sync.has(handle)
            || shared.files.contains_key(&handle)
            || shared.file_paths.contains_key(&handle)
            || shared.file_mappings.contains_key(&handle)
            || shared.stand_ins.contains_key(&handle)
            || shared.procs.snapshots.contains_key(&handle)
            || crate::win32::keyed::is_event(&shared.keyed, handle)
            || shared.nt6.pipe_fs.contains(&handle)
            || crate::win32::nt6::powerreq::is_request(&shared, handle)
        {
            return true;
        }
        shared.pid
    };
    kobj::with(|k| k.owns(pid, handle))
        || crate::win32::dlls::registry::console().input_of(pid, handle).is_some()
        || crate::win32::dlls::registry::console().is_screen(pid, handle)
        || crate::win32::console_base::std_handle_index(handle).is_some()
        || (handle < 0x8000_0000 && crate::win32::registry::handle_path(handle).is_some())
        || crate::win32::registry::is_transaction(pid, handle)
        || crate::win32::sandbox::desktop::is_object(pid, handle)
}

/// `handle` as Windows reads it (#1383): the low two bits of a handle are
/// the program's own (`tag1383.c`: an event's value with 1, 2 or 3 or'ed
/// in sets, waits on, duplicates and closes the event; a file's reads and
/// writes it), so a value OTW did not hand out whose bits cleared name a
/// handle it did is that handle. The pseudo and standard values (-16 up)
/// stay as they are, and so does any value OTW handed out itself that is
/// no multiple of 4 (a console's or window station's). Every handle OTW
/// numbers for the process is a multiple of 4 (#1451), so a handle closed
/// is never read as an open neighbour.
pub fn untag(ctx: &ApiContext, handle: u32) -> u32 {
    if handle & 3 == 0 || handle < 4 || handle >= 0xFFFF_FFF0 || known(ctx, handle) {
        return handle;
    }
    let bare = handle & !3;
    if known(ctx, bare) || crate::win32::sync::was_closed(ctx, bare) {
        bare
    } else {
        handle
    }
}

/// The handle arguments of KERNEL32's and NTDLL's calls that take
/// handles, by their places.
fn handle_args(name: &str) -> &'static [usize] {
    match name {
        "CloseHandle" | "NtClose" | "SetEvent" | "ResetEvent" | "PulseEvent" | "NtSetEvent" | "NtResetEvent" | "NtPulseEvent" | "NtClearEvent" | "ReleaseMutex"
        | "NtReleaseMutant" | "ReleaseSemaphore" | "NtReleaseSemaphore" | "WaitForSingleObject" | "WaitForSingleObjectEx" | "NtWaitForSingleObject"
        | "GetHandleInformation" | "SetHandleInformation" | "ReadFile" | "WriteFile" | "ReadFileEx" | "WriteFileEx" | "GetFileType" | "GetFileSize"
        | "GetFileSizeEx" | "FlushFileBuffers" | "SetFilePointer" | "SetFilePointerEx" | "SetEndOfFile" | "GetFileTime" | "SetFileTime"
        | "GetFileInformationByHandle" | "GetFileInformationByHandleEx" | "SetFileInformationByHandle" | "GetOverlappedResult" | "CancelIo" | "CancelIoEx"
        | "LockFile" | "LockFileEx" | "UnlockFile" | "UnlockFileEx" | "GetExitCodeProcess" | "GetExitCodeThread" | "TerminateProcess" | "TerminateThread"
        | "ResumeThread" | "SuspendThread" | "Wow64SuspendThread" | "GetProcessId" | "GetThreadId" | "SetWaitableTimer" | "SetWaitableTimerEx" | "CancelWaitableTimer"
        | "MapViewOfFile" | "MapViewOfFileEx" | "ConnectNamedPipe" | "DisconnectNamedPipe" | "PeekNamedPipe" | "GetQueuedCompletionStatus"
        | "PostQueuedCompletionStatus" => &[0],
        "SignalObjectAndWait" | "NtSignalAndWaitForSingleObject" => &[0, 1],
        "DuplicateHandle" | "NtDuplicateObject" => &[0, 1, 2],
        _ => &[],
    }
}

/// Take in what another process gave this one among the handles `name`
/// takes (`ipc::adopt_files`: a file, a thread, a file's mapping, #1400),
/// before the call looks at them.
pub fn adopt_given(ctx: &ApiContext, name: &str, args: &[u64]) {
    let handles: Vec<u64> = handle_args(name).iter().filter_map(|&i| args.get(i).copied()).filter(|&h| h >= u64::from(kobj::FIRST_HANDLE)).collect();
    if !handles.is_empty() {
        crate::win32::ipc::adopt_files(ctx, &handles);
    }
}

/// KERNEL32's or NTDLL's `name` with its handles as Windows reads them
/// ([`untag`]); None when none of them changes.
pub fn untagged(ctx: &ApiContext, name: &str, args: &crate::kernel::syscall::Args) -> Option<crate::kernel::syscall::Args> {
    let places = handle_args(name);
    let tagged = |i: usize| narrow(args.wide(i)).filter(|&h| h & 3 != 0 && h < 0xFFFF_FFF0);
    if places.iter().all(|&i| tagged(i).is_none()) {
        return None;
    }
    let mut wide = args.all_wide().to_vec();
    let mut changed = false;
    for &i in places {
        let Some(handle) = tagged(i) else { continue };
        let bare = untag(ctx, handle);
        if bare != handle && i < wide.len() {
            wide[i] = u64::from(bare);
            changed = true;
        }
    }
    changed.then(|| crate::kernel::syscall::Args::from_wide(&wide, args.x64()))
}

/// Whether `handle` is an object that is no file (#1223, #2594): a
/// pseudo handle, or an event, mutex, semaphore, timer, keyed event,
/// completion port, process, thread, token, job, file mapping, registry
/// key, transaction, snapshot, power request, window station or desktop.
pub(crate) fn is_no_file(ctx: &ApiContext, handle: u32) -> bool {
    if handle >= 0xFFFF_FFFE {
        return true;
    }
    let pid = {
        let shared = ctx.shared.borrow();
        if shared.sync.has(handle)
            || shared.file_mappings.contains_key(&handle)
            || shared.procs.snapshots.contains_key(&handle)
            || crate::win32::keyed::is_event(&shared.keyed, handle)
            || crate::win32::nt6::powerreq::is_request(&shared, handle)
            || matches!(shared.stand_ins.get(&handle).copied(), Some("event" | "mutex" | "semaphore"))
        {
            return true;
        }
        shared.pid
    };
    kobj::with(|k| {
        matches!(
            k.get(pid, handle),
            Some(
                kobj::Object::Section { .. }
                    | kobj::Object::ReservedSection { .. }
                    | kobj::Object::FileMapping { .. }
                    | kobj::Object::Process { .. }
                    | kobj::Object::Thread { .. }
                    | kobj::Object::Job { .. }
                    | kobj::Object::Event { .. }
                    | kobj::Object::Mutex { .. }
                    | kobj::Object::Semaphore { .. }
                    | kobj::Object::Timer { .. }
                    | kobj::Object::Token { .. }
                    | kobj::Object::ProcessToken { .. }
            )
        )
    }) || (handle < 0x8000_0000 && crate::win32::registry::handle_path(handle).is_some())
        || crate::win32::registry::is_transaction(pid, handle)
        || crate::win32::sandbox::desktop::is_object(pid, handle)
}

/// The handle `value` is when `_open_osfhandle` takes it (#2389): a
/// file's, folder's, pipe's, socket's, console's or device's, what
/// GetFileType answers a type for (`crt2388.c`). None: no handle of the
/// process's, a mailslot's (`FILE_TYPE_UNKNOWN`), or an object's that is
/// no file.
pub(crate) fn file_like(ctx: &ApiContext, value: u64) -> Option<u32> {
    let handle = narrow(value)?;
    if is_no_handle(ctx, handle) || is_closed_std(ctx, handle) || is_no_file(ctx, handle) {
        return None;
    }
    let pid = ctx.shared.borrow().pid;
    (!kobj::with(|k| matches!(k.get(pid, handle), Some(kobj::Object::Mailslot { .. } | kobj::Object::MailslotFile { .. })))).then_some(handle)
}

/// A handle argument as OTW numbers handles: a 64-bit program's -1 is
/// all ones too; a value above 32 bits is none of OTW's (None).
pub(crate) fn narrow(value: u64) -> Option<u32> {
    match value >> 32 {
        0 => Some(value as u32),
        0xFFFF_FFFF if value as u32 >= 0x8000_0000 => Some(value as u32),
        _ => None,
    }
}

/// The standard value (-10, -11, -12) `handle` is: its index.
pub fn std_index(handle: u32) -> Option<usize> {
    match handle as i32 {
        -10 => Some(0),
        -11 => Some(1),
        -12 => Some(2),
        _ => None,
    }
}

/// Whether `handle` is a standard value whose handle the program closed
/// (#1231), or that stands for the console's standard handle the program
/// closed; or that handle itself (#1244).
pub fn is_closed_std(ctx: &ApiContext, handle: u32) -> bool {
    let shared = ctx.shared.borrow();
    if let Some(i) = std_index(handle) {
        return shared.std_none[i] || (shared.std_handles[i] == 0 && shared.console_std_closed[i]);
    }
    crate::win32::console_base::std_handle_index(handle).is_some_and(|i| shared.std_none[i] || shared.console_std_closed[i])
}

/// What becomes of a handle call on a standard value (#1231).
pub enum Standard {
    /// Answered: its value and the number of its arguments.
    Done(u64, usize),
    /// It goes on with these arguments (the standard handle in place of
    /// the value).
    Args(crate::kernel::syscall::Args),
}

/// KERNEL32's `name` with a standard value (-10, -11, -12) for its
/// handle, as Windows takes it (`std1231.c`, the same on Server 2025 and
/// 2022, 64-bit and 32-bit, with a console, pipes and files):
/// GetFileType, Get/SetHandleInformation, GetFileSizeEx,
/// FlushFileBuffers, ReadFile, WriteFile, DuplicateHandle and CloseHandle
/// work on the process's standard handle. CloseHandle closes it and
/// leaves NULL in its place: GetStdHandle answers NULL and the value is
/// no handle (ERROR_INVALID_HANDLE, `refused`), until SetStdHandle gives
/// it another. A redirected one (a pipe or file its parent gave it, or
/// SetStdHandle) is passed on in place of the value; the console's are
/// the values themselves (`console`), whose inheritance is kept here.
/// None when the call is none of these.
pub fn standard(ctx: &ApiContext, memory: &mut dyn crate::win32::GuestMemory, name: &str, args: &crate::kernel::syscall::Args) -> Option<Standard> {
    let at = match name {
        "GetFileType" | "FlushFileBuffers" | "CloseHandle" | "GetHandleInformation" | "SetHandleInformation" | "GetFileSizeEx" | "ReadFile" | "WriteFile" => 0,
        "DuplicateHandle" if narrow(args.wide(0)) == Some(u32::MAX) => 1,
        _ => return None,
    };
    let handle = narrow(args.wide(at))?;
    // The console's standard handle (GetStdHandle's, #1244): its
    // inheritance is the value's.
    if let Some(index) = crate::win32::console_base::std_handle_index(handle) {
        if !matches!(name, "GetHandleInformation" | "SetHandleInformation") || is_closed_std(ctx, handle) {
            return None;
        }
        return console_information(ctx, memory, name, args, index);
    }
    let index = std_index(handle)?;
    let redirected = ctx.shared.borrow().std_handles[index];
    if is_closed_std(ctx, handle) {
        // No handle: `refused` answers.
        return None;
    }
    if redirected != 0 {
        if name == "CloseHandle" {
            let mut shared = ctx.shared.borrow_mut();
            shared.std_handles[index] = 0;
            shared.std_none[index] = true;
        }
        let mut wide = args.all_wide().to_vec();
        wide[at] = u64::from(redirected);
        return Some(Standard::Args(crate::kernel::syscall::Args::from_wide(&wide, args.x64())));
    }
    // OTW's own output (no console: the headless runner), copied into this
    // process: a handle of its own (`crt::own_output_copy`, #1894).
    if name == "DuplicateHandle" && index > 0 && narrow(args.wide(2)) == Some(u32::MAX) && !crate::win32::dlls::registry::console().is_console(ctx, handle) {
        let Ok(copy) = crate::win32::crt::own_output_copy(ctx, index) else {
            ctx.shared.borrow_mut().last_error = 4; // ERROR_TOO_MANY_OPEN_FILES
            return Some(Standard::Done(0, 7));
        };
        crate::win32::spawn::set_own_inheritable(ctx, copy, args.wide(5) != 0);
        if args.wide(3) != 0 {
            let _ = memory.write_ptr_at(args.wide(3), u64::from(copy));
        }
        // DUPLICATE_CLOSE_SOURCE: the value is closed, as CloseHandle does.
        if args.wide(6) & 1 != 0 {
            ctx.shared.borrow_mut().std_none[index] = true;
        }
        return Some(Standard::Done(1, 7));
    }
    // The console's own.
    if name == "CloseHandle" {
        ctx.shared.borrow_mut().std_none[index] = true;
        return Some(Standard::Done(1, 1));
    }
    console_information(ctx, memory, name, args, index)
}

/// Get/SetHandleInformation of the console's standard handle `index`:
/// whether it is inherited.
fn console_information(ctx: &ApiContext, memory: &mut dyn crate::win32::GuestMemory, name: &str, args: &crate::kernel::syscall::Args, index: usize) -> Option<Standard> {
    match name {
        "GetHandleInformation" => {
            let inherit = !ctx.shared.borrow().std_not_inherited[index];
            let _ = memory.write_u32(args.wide(1) as u32, u32::from(inherit));
            Some(Standard::Done(1, 2))
        }
        "SetHandleInformation" => {
            // (handle, mask, flags): HANDLE_FLAG_INHERIT is all it keeps.
            if args.wide(1) & 1 != 0 {
                ctx.shared.borrow_mut().std_not_inherited[index] = args.wide(2) & 1 == 0;
            }
            Some(Standard::Done(1, 3))
        }
        _ => None,
    }
}

/// KERNEL32's `name` when no part of OTW answered it for its handle
/// (#2338): GetHandleInformation and SetHandleInformation fail with
/// ERROR_INVALID_HANDLE, as Windows does for a value that is no handle,
/// instead of ending the program. Its error and the number of its
/// arguments; None for any other call.
pub fn unanswered(name: &str) -> Option<(u32, usize)> {
    match name {
        "GetHandleInformation" => Some((ERROR_INVALID_HANDLE, 2)),
        "SetHandleInformation" => Some((ERROR_INVALID_HANDLE, 3)),
        _ => None,
    }
}

/// Whether KERNEL32's `name` fails for its handle as Windows does (see
/// the module): its error and the number of its arguments (it returns
/// 0, FALSE or FILE_TYPE_UNKNOWN), or None to go on as before.
pub fn refused(ctx: &ApiContext, name: &str, args: &[u64]) -> Option<(u32, usize)> {
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    let (handle, count) = match name {
        "GetFileType" | "FlushFileBuffers" | "CloseHandle" => (arg(0), 1),
        "GetHandleInformation" => (arg(0), 2),
        "SetHandleInformation" => (arg(0), 3),
        // (Of this process's own: its source process the pseudo handle.)
        "DuplicateHandle" if narrow(arg(0)) == Some(u32::MAX) => (arg(1), 7),
        "GetFileSizeEx" => (arg(0), 2),
        "ReadFile" | "WriteFile" => (arg(0), 5),
        _ => return None,
    };
    // A value above 32 bits (a 64-bit module's base) is none of OTW's
    // handles (#1383).
    let Some(handle) = narrow(handle) else {
        return Some((ERROR_INVALID_HANDLE, count));
    };
    // A standard value whose handle was closed (#1231).
    if is_closed_std(ctx, handle) {
        return Some((ERROR_INVALID_HANDLE, count));
    }
    // A file handle without the right (#1400, `faccess1400.c`): ReadFile
    // needs FILE_READ_DATA, WriteFile FILE_WRITE_DATA or FILE_APPEND_DATA.
    use crate::win32::sync::access;
    match name {
        "ReadFile" if access::file_denies(ctx, handle, access::FILE_READ_DATA) => return Some((ERROR_ACCESS_DENIED, count)),
        "WriteFile" if access::file_denies(ctx, handle, access::FILE_WRITE_DATA | access::FILE_APPEND_DATA) => return Some((ERROR_ACCESS_DENIED, count)),
        _ => {}
    }
    if matches!(name, "GetFileSizeEx" | "ReadFile" | "WriteFile") {
        return None;
    }
    if is_no_handle(ctx, handle) {
        return Some((ERROR_INVALID_HANDLE, count));
    }
    match name {
        "GetFileType" | "FlushFileBuffers" if is_no_file(ctx, handle) => Some((ERROR_INVALID_HANDLE, count)),
        "FlushFileBuffers" if crate::win32::ipc::flush::denied(ctx, handle) => Some((ERROR_ACCESS_DENIED, count)),
        "SetHandleInformation" if handle >= 0xFFFF_FFFE => Some((ERROR_ACCESS_DENIED, count)),
        _ => None,
    }
}

#[cfg(all(test, feature = "std"))]
#[path = "no_handle_tests.rs"]
mod tests;
