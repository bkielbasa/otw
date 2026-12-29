//! Folder change notifications (#1831): FindFirstChangeNotification,
//! FindNextChangeNotification, FindCloseChangeNotification and
//! ReadDirectoryChangesW, over the system's registry of watched folders
//! (`platform::fs_watch`), which the file layer tells of every change it
//! makes, whichever process makes it.
//!
//! FindFirstChangeNotification's handle is an event of the system's
//! (`kobj`, so a change made by any process can set it): set by the first
//! change after it was made or after FindNextChangeNotification, which
//! unsets it; a change in between sets it again at once (Windows keeps it
//! for the handle). ReadDirectoryChangesW watches its folder from its
//! first call, keeping what changes between calls (up to that call's
//! buffer; past it the next call gets TRUE with 0 bytes: look again); a
//! call gets FILE_NOTIFY_INFORMATION records at once if there are any,
//! else it waits (synchronous), or ends later (overlapped: its event, the
//! handle's completion port, its completion routine). CancelIo ends a
//! call under way with STATUS_CANCELLED, the handle closed with
//! STATUS_NOTIFY_CLEANUP, the folder deleted with STATUS_DELETE_PENDING.
//!
//! What a change does (`changed`) is told from wherever the file layer
//! made it, the kernel's objects locked or not (a handle's file written
//! back as it goes): the events are set at once when the objects can be
//! had, else at the next call of any process (`drain`). The calls under
//! way end in their own process (`poll`, from its waits), woken by
//! `kobj::notify`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::platform::fs_watch;
use crate::win32::{kobj, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_PATH_NOT_FOUND: u32 = 3;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_OPERATION_ABORTED: u32 = 995;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_DIRECTORY: u32 = 267;
const ERROR_NOT_FOUND: u32 = 1168;

const STATUS_SUCCESS: u64 = 0;
pub(crate) const STATUS_NOTIFY_CLEANUP: u64 = 0x0000_010B;
pub(crate) const STATUS_NOTIFY_ENUM_DIR: u64 = 0x0000_010C;
pub(crate) const STATUS_CANCELLED: u64 = 0xC000_0120;
pub(crate) const STATUS_DELETE_PENDING: u64 = 0xC000_0056;

const INVALID_HANDLE_VALUE: u32 = u32::MAX;

/// Whose a watch is.
#[derive(Clone, Debug)]
struct Owner {
    watch: u64,
    pid: u32,
    handle: u32,
    /// FindFirstChangeNotification's: its event (the object `kobj` has),
    /// and whether the next change sets it.
    find: Option<(u64, bool)>,
}

static OWNERS: Mutex<Vec<Owner>> = Mutex::new(Vec::new());
static COUNT: AtomicUsize = AtomicUsize::new(0);
/// Watches that changed whose event is still to be set (`drain`).
static DUE: Mutex<Vec<u64>> = Mutex::new(Vec::new());
static ANY_DUE: AtomicBool = AtomicBool::new(false);
/// Synchronous calls waiting: process, thread, watch.
static WAITING: Mutex<Vec<(u32, u32, u64)>> = Mutex::new(Vec::new());

fn owners() -> std::sync::MutexGuard<'static, Vec<Owner>> {
    OWNERS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn due() -> std::sync::MutexGuard<'static, Vec<u64>> {
    DUE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn waiting() -> std::sync::MutexGuard<'static, Vec<(u32, u32, u64)>> {
    WAITING.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn pid(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().pid
}

fn set_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

/// An overlapped ReadDirectoryChangesW under way.
#[derive(Clone, Copy, Debug)]
struct Request {
    handle: u32,
    watch: u64,
    /// The program's buffer and OVERLAPPED whole: a 64-bit program's may
    /// be above 4 GiB (#1979).
    buffer: u64,
    len: u32,
    overlapped: u64,
}

/// This process's calls under way.
#[derive(Default)]
pub struct Requests(Vec<Request>);

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "FindFirstChangeNotificationA" => 3,
        "FindNextChangeNotification" | "FindCloseChangeNotification" => 1,
        "ReadDirectoryChangesW" => 8,
        _ => return None,
    })
}

/// The hook the file layer calls (`fs_watch::set_hook`), made once.
fn hooked() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| fs_watch::set_hook(changed));
}

/// Watches `ids` changed (from wherever the file layer made the change).
fn changed(ids: &[u64]) {
    if COUNT.load(Ordering::Relaxed) == 0 {
        return;
    }
    due().extend_from_slice(ids);
    ANY_DUE.store(true, Ordering::SeqCst);
    try_drain();
    // (The calls under way end in their own processes, which look again.)
    kobj::notify();
}

/// Set the events of the watches that changed, if the kernel's objects
/// can be had now.
fn try_drain() {
    let ids = std::mem::take(&mut *due());
    if ids.is_empty() {
        return;
    }
    let mut signal = Vec::new();
    {
        let mut owners = owners();
        for owner in owners.iter_mut() {
            if let Some((object, armed)) = owner.find.as_mut() {
                if *armed && ids.contains(&owner.watch) {
                    signal.push((owner.pid, owner.handle, *object, owner.watch));
                    *armed = false;
                }
            }
        }
    }
    if signal.is_empty() {
        ANY_DUE.store(!due().is_empty(), Ordering::SeqCst);
        return;
    }
    let set = kobj::try_with(|k| {
        let mut closed = Vec::new();
        for &(pid, handle, object, watch) in &signal {
            if k.object_id(pid, handle) == Some(object) {
                k.set_event(pid, handle, true);
            } else {
                closed.push(watch);
            }
        }
        closed
    });
    match set {
        Some(closed) => {
            for &(_, _, _, watch) in &signal {
                // (Signalled: what follows is for after the next FindNext.)
                let _ = fs_watch::take(watch, None);
            }
            for watch in closed {
                forget(watch);
            }
        }
        None => {
            // Again later, armed as before.
            let mut owners = owners();
            for owner in owners.iter_mut() {
                if let Some((_, armed)) = owner.find.as_mut() {
                    if signal.iter().any(|s| s.3 == owner.watch) {
                        *armed = true;
                    }
                }
            }
            due().extend(signal.iter().map(|s| s.3));
        }
    }
    ANY_DUE.store(!due().is_empty(), Ordering::SeqCst);
}

/// The events of changes told while the kernel's objects were locked: set
/// now (a call of any process, a wait's round).
pub fn drain() {
    if ANY_DUE.load(Ordering::Relaxed) {
        try_drain();
    }
}

fn forget(watch: u64) {
    fs_watch::unwatch(watch);
    let mut owners = owners();
    let before = owners.len();
    owners.retain(|o| o.watch != watch);
    COUNT.fetch_sub(before - owners.len(), Ordering::Relaxed);
}

fn owner_of(pid: u32, handle: u32) -> Option<Owner> {
    owners().iter().find(|o| o.pid == pid && o.handle == handle).cloned()
}

/// The folder `guest` names on the host, and the error a watch of it
/// fails with.
fn folder(ctx: &ApiContext, guest: &[u8]) -> Result<String, u32> {
    let host = crate::win32::crt::resolve(ctx, guest, crate::win32::security::FileOp::Read)?;
    if host.is_dir() {
        return Ok(host.to_string_lossy().into_owned());
    }
    if host.exists() {
        return Err(ERROR_DIRECTORY);
    }
    let parent = host.parent().is_some_and(|p| p.is_dir());
    Err(if parent { ERROR_FILE_NOT_FOUND } else { ERROR_PATH_NOT_FOUND })
}

/// The FILE_NOTIFY_CHANGE_* bits a call may give.
fn filter_ok(filter: u32) -> bool {
    filter != 0 && filter & !fs_watch::ALL == 0
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    hooked();
    drain();
    let arg = |i: usize| args[i];
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    let fail = |code: u32, value: u32| {
        set_error(ctx, code);
        Some(ApiOutcome::new(value, count))
    };
    match name {
        // (path, watch subtree, filter): a handle to wait on.
        "FindFirstChangeNotificationA" => {
            if !filter_ok(arg(2)) {
                return fail(ERROR_INVALID_PARAMETER, INVALID_HANDLE_VALUE);
            }
            let guest = crate::win32::crt::read_path_at(ctx, memory, crate::win32::x64::whole_arg(ctx, args, 0));
            let folder = match folder(ctx, &guest) {
                Ok(folder) => folder,
                Err(code) => return fail(code, INVALID_HANDLE_VALUE),
            };
            let event = crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", crate::win32::ImportName::named("CreateEventA"), &[0, 1, 0, 0], 0)
                .map_or(0, |o| o.value);
            if event == 0 || !crate::win32::sync::share(ctx, event) {
                return fail(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES, INVALID_HANDLE_VALUE);
            }
            let me = pid(ctx);
            let Some(object) = kobj::with(|k| k.object_id(me, event)) else {
                return fail(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES, INVALID_HANDLE_VALUE);
            };
            let watch = fs_watch::watch(&folder, arg(1) != 0, arg(2), None);
            owners().push(Owner { watch, pid: me, handle: event, find: Some((object, true)) });
            COUNT.fetch_add(1, Ordering::Relaxed);
            ok(event)
        }
        // (handle): the event unset, set again at once if a change came
        // since it was set. (A handle closed: FALSE, the last error left
        // as it was, `dir1831.c w-next-closed`.)
        "FindNextChangeNotification" => {
            let me = pid(ctx);
            let Some(owner) = owner_of(me, arg(0)).filter(|o| o.find.is_some() && !crate::win32::sync::was_closed(ctx, arg(0))) else {
                return ok(0);
            };
            crate::win32::sync::reset_event(&mut ctx.shared.borrow_mut().sync, arg(0));
            let now = fs_watch::ready(owner.watch);
            if now {
                let _ = fs_watch::take(owner.watch, None);
                crate::win32::sync::signal(ctx, arg(0));
            }
            if let Some(o) = owners().iter_mut().find(|o| o.watch == owner.watch) {
                o.find = o.find.map(|(object, _)| (object, !now));
            }
            ok(1)
        }
        "FindCloseChangeNotification" => {
            let me = pid(ctx);
            let Some(owner) = owner_of(me, arg(0)).filter(|o| o.find.is_some() && !crate::win32::sync::was_closed(ctx, arg(0))) else {
                return fail(ERROR_INVALID_HANDLE, 0);
            };
            forget(owner.watch);
            let closed = crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", crate::win32::ImportName::named("CloseHandle"), &[arg(0)], 0).map_or(0, |o| o.value);
            ok(closed)
        }
        "ReadDirectoryChangesW" => read_changes(ctx, memory, args, count),
        _ => None,
    }
}

/// The watch of this process's folder handle `handle`, made by its first
/// call with that call's subtree, filter and buffer.
fn watch_of(ctx: &ApiContext, handle: u32, subtree: bool, filter: u32, len: u32) -> Result<u64, u32> {
    let me = pid(ctx);
    if let Some(owner) = owner_of(me, handle).filter(|o| o.find.is_none()) {
        return Ok(owner.watch);
    }
    let guest = {
        let shared = ctx.shared.borrow();
        if !shared.files.contains_key(&handle) {
            return Err(ERROR_INVALID_HANDLE);
        }
        shared.file_paths.get(&handle).cloned().ok_or(ERROR_INVALID_PARAMETER)?
    };
    let folder = folder(ctx, &guest).map_err(|_| ERROR_INVALID_PARAMETER)?;
    let watch = fs_watch::watch(&folder, subtree, filter, Some(len as usize));
    owners().push(Owner { watch, pid: me, handle, find: None });
    COUNT.fetch_add(1, Ordering::Relaxed);
    Ok(watch)
}

/// FILE_NOTIFY_INFORMATION records of `taken` for a buffer of `len`
/// bytes, and the status a call ends with.
pub(crate) fn encode(taken: &fs_watch::Taken, len: u32) -> (u64, Vec<u8>) {
    if taken.gone {
        return (STATUS_DELETE_PENDING, Vec::new());
    }
    let size: usize = taken.records.iter().map(fs_watch::Record::size).sum();
    if taken.overflow || size > len as usize {
        return (STATUS_NOTIFY_ENUM_DIR, Vec::new());
    }
    let mut out = Vec::with_capacity(size);
    for (i, record) in taken.records.iter().enumerate() {
        let name: Vec<u16> = record.name.encode_utf16().collect();
        let next = if i + 1 == taken.records.len() { 0 } else { record.size() as u32 };
        let start = out.len();
        out.extend_from_slice(&next.to_le_bytes());
        out.extend_from_slice(&record.action.to_le_bytes());
        out.extend_from_slice(&(2 * name.len() as u32).to_le_bytes());
        for unit in name {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out.resize(start + record.size(), 0);
    }
    // (The last record's padding is not counted.)
    if let Some(last) = taken.records.last() {
        out.truncate(size - last.size() + 12 + 2 * last.name.encode_utf16().count());
    }
    (STATUS_SUCCESS, out)
}

/// What watch `watch` has for a call of `len` bytes now, if anything.
fn take_for(watch: u64, len: u32) -> Option<(u64, Vec<u8>)> {
    if !fs_watch::ready(watch) {
        return None;
    }
    let taken = fs_watch::take(watch, Some(len as usize))?;
    Some(encode(&taken, len))
}

/// (folder handle, buffer, its length, watch subtree, filter, &bytes,
/// OVERLAPPED, completion routine)
fn read_changes(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u32], count: usize) -> Option<ApiOutcome> {
    // (The buffer, the count, the OVERLAPPED and the routine whole, #1979.)
    let w = |i: usize| crate::win32::x64::whole_arg(ctx, a, i);
    let (handle, buffer, len, subtree, filter, returned, overlapped, routine) = (a[0], w(1), a[2], a[3] != 0, a[4], w(5), w(6), w(7));
    let fail = |code: u32| {
        set_error(ctx, code);
        Some(ApiOutcome::new(0, count))
    };
    if !filter_ok(filter) {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let watch = match watch_of(ctx, handle, subtree, filter, len) {
        Ok(watch) => watch,
        Err(code) => return fail(code),
    };
    // The folder deleted: the call under way ended with
    // STATUS_DELETE_PENDING (ERROR_ACCESS_DENIED), and every call after
    // fails so at once (`dir1831.c c-gone-again`).
    if fs_watch::is_gone(watch) {
        return fail(ERROR_ACCESS_DENIED);
    }
    let asynchronous = overlapped != 0 && crate::win32::kernel32::is_overlapped_file(ctx, handle);
    if !asynchronous {
        let (me, thread) = (pid(ctx), memory.current_thread());
        loop {
            // (Before the look: a change after it ends the sleep below.)
            let since = kobj::generation();
            if let Some((status, bytes)) = take_for(watch, len) {
                waiting().retain(|w| (w.0, w.1) != (me, thread));
                let _ = memory.write_bytes_at(buffer, &bytes);
                if returned != 0 {
                    let _ = memory.write_u32_at(returned, bytes.len() as u32);
                }
                return match status {
                    STATUS_DELETE_PENDING => fail(ERROR_ACCESS_DENIED),
                    _ => Some(ApiOutcome::new(1, count)),
                };
            }
            {
                let mut w = waiting();
                if !w.contains(&(me, thread, watch)) {
                    w.push((me, thread, watch));
                }
            }
            if crate::win32::sync::off_cpu_for_pipe(ctx, memory, u32::MAX) {
                // (The call is made again when the thread runs.)
                return Some(ApiOutcome::new(0, count));
            }
            // Where it stands (the first thread, one on a CPU of its own),
            // asleep until the next change (`changed` notifies): it
            // napped in Sleep(1) (#2250).
            if !crate::win32::ipc::sleep_here(ctx, memory, &[], since, None) {
                waiting().retain(|w| (w.0, w.1) != (me, thread));
                return fail(ERROR_OPERATION_ABORTED);
            }
        }
    }
    let request = Request { handle, watch, buffer, len, overlapped };
    if routine != 0 {
        // (Its hEvent is the program's, neither unset nor set: as
        // ReadFileEx's, `io_routines`.)
        crate::win32::kernel32::quiet_event(ctx, overlapped, true);
    }
    crate::win32::kernel32::start_handle_io(ctx, memory, overlapped);
    if routine != 0 {
        crate::win32::io_routines::watch(ctx, memory, handle, overlapped, routine, 0, crate::win32::io_routines::Kind::File, false);
    }
    ctx.shared.borrow_mut().ext.get_mut::<Requests>().0.push(request);
    poll(ctx, memory);
    Some(ApiOutcome::new(1, count))
}

/// End an overlapped call.
fn finish(ctx: &ApiContext, memory: &mut dyn GuestMemory, request: Request, status: u64, bytes: &[u8]) {
    let _ = memory.write_bytes_at(request.buffer, bytes);
    crate::win32::kernel32::end_handle_io(ctx, memory, request.handle, request.overlapped, status, bytes.len() as u32, false, false);
    crate::win32::kernel32::quiet_event(ctx, request.overlapped, false);
}

/// End this process's calls whose watch has something now. Whether any
/// ended.
pub fn poll(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    drain();
    let ready: Vec<(Request, (u64, Vec<u8>))> = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(requests) = shared.ext.find_mut::<Requests>() else { return false };
        let mut ready = Vec::new();
        let mut i = 0;
        while i < requests.0.len() {
            let request = requests.0[i];
            // (One call at a time takes a watch's changes: the first.)
            let first = requests.0[..i].iter().all(|r| r.watch != request.watch);
            match first.then(|| take_for(request.watch, request.len)).flatten() {
                Some(result) => {
                    requests.0.remove(i);
                    ready.push((request, result));
                }
                None => i += 1,
            }
        }
        ready
    };
    let any = !ready.is_empty();
    for (request, (status, bytes)) in ready {
        finish(ctx, memory, request, status, &bytes);
    }
    if any {
        crate::win32::io_routines::look(ctx, memory);
    }
    any
}

/// Whether this process has calls under way.
pub fn has_pending(ctx: &ApiContext) -> bool {
    COUNT.load(Ordering::Relaxed) != 0 && ctx.shared.borrow().ext.find::<Requests>().is_some_and(|r| !r.0.is_empty())
}

/// Whether `handle`'s call on `overlapped` is under way (a wait for it
/// in GetOverlappedResult waits).
pub fn is_pending(ctx: &ApiContext, handle: u32, overlapped: u64) -> bool {
    COUNT.load(Ordering::Relaxed) != 0
        && ctx.shared.borrow().ext.find::<Requests>().is_some_and(|r| r.0.iter().any(|q| q.handle == handle && q.overlapped == overlapped))
}

/// Whether thread `thread` of `pid`, off the CPU in a synchronous call,
/// may go on.
pub fn over(pid: u32, thread: u32) -> bool {
    if COUNT.load(Ordering::Relaxed) == 0 {
        return false;
    }
    let watch = waiting().iter().find(|w| w.0 == pid && w.1 == thread).map(|w| w.2);
    watch.is_some_and(fs_watch::ready)
}

/// End `handle`'s calls under way (`overlapped`'s alone, if given) with
/// `status`. Whether there were any.
fn end_calls(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, overlapped: Option<u64>, status: u64) -> bool {
    let ended: Vec<Request> = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(requests) = shared.ext.find_mut::<Requests>() else { return false };
        let (ended, keep) = std::mem::take(&mut requests.0).into_iter().partition(|r| r.handle == handle && overlapped.is_none_or(|o| o == r.overlapped));
        requests.0 = keep;
        ended
    };
    let any = !ended.is_empty();
    for request in ended {
        finish(ctx, memory, request, status, &[]);
    }
    if any {
        crate::win32::io_routines::look(ctx, memory);
    }
    any
}

/// CancelIo / CancelIoEx of `handle`: its calls end with
/// STATUS_CANCELLED. Whether it had any (else CancelIoEx fails with
/// ERROR_NOT_FOUND, the caller's to say).
pub fn cancel(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, overlapped: Option<u64>) -> bool {
    COUNT.load(Ordering::Relaxed) != 0 && end_calls(ctx, memory, handle, overlapped, STATUS_CANCELLED)
}

/// The error CancelIoEx of nothing under way fails with.
pub const CANCEL_NOTHING: u32 = ERROR_NOT_FOUND;

/// `handle` of this process is being closed: its calls under way end
/// with STATUS_NOTIFY_CLEANUP, and its watch goes.
pub fn closing(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) {
    if COUNT.load(Ordering::Relaxed) == 0 {
        return;
    }
    let Some(owner) = owner_of(pid(ctx), handle) else { return };
    end_calls(ctx, memory, handle, None, STATUS_NOTIFY_CLEANUP);
    forget(owner.watch);
}

#[cfg(test)]
#[path = "dirwatch/tests.rs"]
mod tests;
