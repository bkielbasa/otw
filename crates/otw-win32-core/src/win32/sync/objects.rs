//! Kernel objects: handles made, named, opened, shared, closed and signalled; waitable timers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// CloseHandle of this process's own event, mutex, semaphore, waitable
/// timer, thread or process handle, or of its handle to one shared with
/// other processes (#305). Whether it was one. The handle is invalid from
/// now on; the object goes at once, or once the waits under way on it
/// end (a wait holds its objects, as on Windows). A thread or process
/// goes on as before: only the handle closes. A shared object lives on
/// while any process has a handle to it (`kobj`); a named one's name goes
/// with its last handle.
pub fn close(ctx: &ApiContext, handle: u32) -> bool {
    // (A value of `kobj`'s handed out again: closed no more, #1479.)
    crate::win32::handle_values::forget_reissued(ctx);
    // (A shared one this process has not used yet.)
    adopt(ctx, handle);
    if closed_elsewhere(ctx, handle) {
        // Another process closed it (#330): closing it again fails.
        return false;
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        let sync = &mut shared.sync;
        if !sync.objects.contains_key(&handle) && !sync.shared.contains_key(&handle) {
            return false;
        }
        if !sync.closed.insert(handle) {
            // A zombie closed again.
            return false;
        }
        // A closed timer of the process's own (its one handle) makes no
        // more calls. A shared one's routine lives while the timer does,
        // through any handle (#330: `forget_closed_timers`).
        sync.apcs.cancel(crate::win32::apc::TimerKey::Own(handle));
        sync.zombies.insert(handle);
        sync.turns.closed(handle);
        crate::kernel::terminate::forget_handle(shared.pid, handle);
        // (No longer another process's to duplicate out, #1429.)
        crate::win32::kobj::exported::withdraw(shared.pid, handle);
    }
    // A completion port's packets go and its waiters wake (#1490).
    crate::win32::kernel32::close_port(ctx, handle);
    sweep(ctx);
    true
}

/// Whether the program closed `handle` (CloseHandle), which is no longer
/// valid (#305).
pub fn was_closed(ctx: &ApiContext, handle: u32) -> bool {
    crate::win32::handle_values::forget_reissued(ctx);
    ctx.shared.borrow().sync.closed.contains(&handle) || closed_elsewhere(ctx, handle)
}

/// Whether this process's handle to a shared event, mutex, semaphore or
/// timer was closed by another process: `DuplicateHandle(this process,
/// handle, ..., DUPLICATE_CLOSE_SOURCE)` there revokes it in `kobj`
/// (`Kernel::revoke`), which this process's state does not see (#330).
/// It is then closed here as if the program had closed it: a later use
/// fails with ERROR_INVALID_HANDLE, and a wait under way on it holds the
/// object until it ends (#335). That goes for a handle this process had
/// not used yet, too.
fn closed_elsewhere(ctx: &ApiContext, handle: u32) -> bool {
    let (me, known, closed) = {
        let shared = ctx.shared.borrow();
        (shared.pid, shared.sync.shared.get(&handle).copied(), shared.sync.closed.contains(&handle))
    };
    if closed {
        return false;
    }
    let pid = match known {
        Some(pid) => pid,
        // (Not taken in yet: only a revoked handle is looked for, and only
        // while there are any.)
        None if handle >= crate::win32::kobj::FIRST_HANDLE && crate::win32::kobj::any_revoked() => me,
        None => return false,
    };
    let gone = crate::win32::kobj::with(|k| k.revoked(pid, handle) || (known.is_some() && k.get(pid, handle).is_none()));
    if !gone {
        return false;
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        let sync = &mut shared.sync;
        sync.shared.insert(handle, pid);
        sync.closed.insert(handle);
        sync.zombies.insert(handle);
    }
    sweep(ctx);
    true
}

/// Whether `handle` is one the program closed (`sync` borrowed already).
pub fn closed_in(sync: &SyncState, handle: u32) -> bool {
    sync.closed.contains(&handle)
}

/// A call given a closed handle (#305): ERROR_INVALID_HANDLE, and true.
pub(super) fn refuse_closed(ctx: &ApiContext, handle: u32) -> bool {
    if !was_closed(ctx, handle) {
        return false;
    }
    ctx.shared.borrow_mut().last_error = ERROR_INVALID_HANDLE;
    true
}

/// Let go the objects of closed handles that no wait holds any more.
pub(super) fn sweep(ctx: &ApiContext) {
    let mut gone: Vec<u32> = Vec::new();
    let gone_shared: Vec<(u32, u32)> = {
        let mut shared = ctx.shared.borrow_mut();
        let me = shared.pid;
        let sync = &mut shared.sync;
        if sync.zombies.is_empty() {
            return;
        }
        let held: HashSet<u32> = sync
            .waits
            .values()
            .chain(sync.resumed.values())
            .flat_map(|wait| wait.handles.iter().copied())
            .chain(sync.active.iter().flat_map(|(_, active)| active.handles.iter().copied()))
            .collect();
        let zombies: Vec<u32> = sync.zombies.iter().copied().filter(|h| !held.contains(h)).collect();
        let mut gone_shared = Vec::new();
        for handle in zombies {
            sync.zombies.remove(&handle);
            sync.access.remove(&handle);
            if sync.objects.remove(&handle).is_some() {
                sync.processes.retain(|&h| h != handle);
                if handle >= crate::win32::kobj::FIRST_HANDLE && !sync.shared.contains_key(&handle) {
                    // A thread handle another process gave (#1400): its
                    // handle in `kobj` goes too.
                    gone_shared.push((me, handle));
                }
            }
            if let Some(pid) = sync.shared.remove(&handle) {
                gone_shared.push((pid, handle));
            }
            gone.push(handle);
        }
        gone_shared
    };
    if !gone_shared.is_empty() {
        crate::win32::kobj::with(|k| {
            for (pid, handle) in gone_shared {
                k.close(pid, handle);
            }
        });
    }
    // Their values, to be handed out again once nothing names them (#1466).
    for handle in gone {
        // (A closed completion port's queue, once nothing posts to it:
        // #1490.)
        crate::win32::kernel32::forget_port(ctx, handle);
        crate::win32::handle_values::closed(ctx, handle);
    }
}

/// Whether `id` is this process's first thread.
pub fn is_main_thread(ctx: &ApiContext, id: u32) -> bool {
    ctx.shared.borrow().main_thread == id
}

/// What a handle of this process's synchronization objects is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectKind {
    Event,
    Mutex,
    Semaphore,
    /// A waitable timer.
    Timer,
    Other,
}

pub(super) fn object_kind_shared(pid: u32, handle: u32) -> Option<ObjectKind> {
    crate::win32::kobj::with(|k| k.sync_kind(pid, handle))
}

pub fn object_kind(ctx: &ApiContext, handle: u32) -> Option<ObjectKind> {
    let shared_with = ctx.shared.borrow().sync.shared.get(&handle).copied();
    if let Some(pid) = shared_with {
        return crate::win32::kobj::with(|k| k.sync_kind(pid, handle));
    }
    Some(match ctx.shared.borrow().sync.objects.get(&handle)? {
        Object::Event { .. } => ObjectKind::Event,
        Object::Mutex { .. } => ObjectKind::Mutex,
        Object::Semaphore { .. } => ObjectKind::Semaphore,
        Object::Timer { .. } => ObjectKind::Timer,
        _ => ObjectKind::Other,
    })
}

/// The thread id behind a thread handle (or the current thread's pseudo
/// handle).
pub fn thread_id_of(ctx: &ApiContext, memory: &dyn GuestMemory, handle: u32) -> Option<u32> {
    if handle == 0xFFFF_FFFE {
        return Some(memory.current_thread());
    }
    match ctx.shared.borrow().sync.objects.get(&handle) {
        Some(Object::Thread { id, .. }) | Some(Object::RemoteThread { id, .. }) => Some(*id),
        // A started program's first thread (#1220).
        Some(Object::Process { thread: Some(id), .. }) => Some(*id),
        _ => None,
    }
}

/// The process of the thread a handle names (GetProcessIdOfThread): this
/// process for the calling thread and its own threads, the owner for
/// another process's (OpenThread) and for the first thread of a program
/// this one started (#1220). None for a handle that names no thread.
pub fn thread_process_of(ctx: &ApiContext, handle: u32) -> Option<u32> {
    if handle == 0xFFFF_FFFE {
        return Some(ctx.shared.borrow().pid);
    }
    let shared = ctx.shared.borrow();
    match shared.sync.objects.get(&handle) {
        Some(Object::Thread { .. }) => Some(shared.pid),
        Some(Object::RemoteThread { pid, .. }) | Some(Object::Process { pid, thread: Some(_), .. }) => Some(*pid),
        _ => None,
    }
}

/// The thread a handle names, as NtQueryInformationThread tells of it
/// (#1327): its process, its id and its exit code once it ended. None for
/// a handle that names no thread.
pub fn thread_of(ctx: &ApiContext, memory: &dyn GuestMemory, handle: u32) -> Option<ThreadOf> {
    super::threads::refresh_processes(ctx);
    let id = thread_id_of(ctx, memory, handle)?;
    let pid = thread_process_of(ctx, handle)?;
    let exit = match ctx.shared.borrow().sync.objects.get(&handle) {
        Some(Object::Thread { exit, .. }) | Some(Object::Process { exit, .. }) => *exit,
        // Another process's: its code is not known here.
        Some(Object::RemoteThread { id, .. }) if !crate::win32::tid::alive(*id) => Some(0),
        _ => None,
    };
    Some(ThreadOf { pid, id, exit })
}

/// See [`thread_of`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThreadOf {
    pub pid: u32,
    pub id: u32,
    pub exit: Option<u32>,
}

/// A thread of this process, as NtQueryInformationThread tells of it
/// (#1327): its TEB (0 when not known) and its start address, the routine
/// CreateThread was given, else the program's entry point (its first
/// thread's, as on Windows).
pub fn thread_facts(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32) -> (u64, u64) {
    let teb = if id == memory.current_thread() {
        u64::from(memory.current_tib())
    } else {
        memory.thread_teb(id).or_else(|| ctx.shared.borrow().sync.tebs.get(&id).map(|&t| u64::from(t))).unwrap_or(0)
    };
    let routine = ctx.shared.borrow().sync.start_routines.get(&id).copied();
    let start = match routine {
        Some(start) => u64::from(start),
        None => program_entry(memory).unwrap_or(0),
    };
    (teb, start)
}

/// The program's entry point: its image (the PEB's ImageBaseAddress)
/// and the headers' AddressOfEntryPoint.
fn program_entry(memory: &mut dyn GuestMemory) -> Option<u64> {
    let teb = memory.current_tib();
    let wide = memory.ptr_size() == 8;
    let base = if wide {
        let peb = memory.read_u64(teb + 0x60)? as u32;
        memory.read_u64(peb + 0x10)?
    } else {
        let peb = memory.read_u32(teb + 0x30)?;
        u64::from(memory.read_u32(peb + 8)?)
    };
    // (A program mapped twice is named at its high base, #1470: its
    // headers read at the low view.)
    let low = crate::win32::vmem::images::low_base(memory, base).filter(|&low| low != 0)?;
    let headers = low + memory.read_u32(low + 0x3C)?;
    let entry = memory.read_u32(headers + 0x28)?;
    (entry != 0).then_some(base + u64::from(entry))
}

/// Whether the thread a handle names has ended (a handle that names no
/// thread: ended).
pub fn thread_handle_ended(ctx: &ApiContext, handle: u32) -> bool {
    match ctx.shared.borrow().sync.objects.get(&handle) {
        Some(Object::Thread { exit, .. }) => exit.is_some(),
        Some(Object::RemoteThread { id, .. }) => !crate::win32::tid::alive(*id),
        Some(Object::Process { thread: Some(id), exit, .. }) => exit.is_some() || !crate::win32::tid::alive(*id),
        _ => true,
    }
}

/// The process of another process's thread a handle names (OpenThread,
/// or the first thread of a program this one started).
pub fn remote_thread_process(ctx: &ApiContext, handle: u32) -> Option<u32> {
    match ctx.shared.borrow().sync.objects.get(&handle) {
        Some(Object::RemoteThread { pid, .. }) | Some(Object::Process { pid, thread: Some(_), .. }) => Some(*pid),
        _ => None,
    }
}

/// A new object (NULL when every handle value is in use). One with a name is the session's, in the kernel objects
/// every process sees (`kobj`): the one of that name if there is one
/// (ERROR_ALREADY_EXISTS), which may be another process's (#290).
pub(super) fn create(ctx: &ApiContext, name: Option<String>, object: Object) -> u32 {
    if let Some(name) = name {
        if let Some(handle) = create_named(ctx, &name, &object) {
            return handle;
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    // (NULL, ERROR_NO_SYSTEM_RESOURCES: every handle value in use, #1466.)
    let Some(handle) = shared.alloc_kernel_handle() else { return 0 };
    if matches!(object, Object::Process { exit: None, .. }) {
        shared.sync.processes.push(handle);
    }
    if let Object::Thread { id, exit } = object {
        let known = shared.sync.threads.entry(id).or_insert(None);
        if exit.is_some() {
            *known = exit;
        }
        // (Readable without the process's lock, for TerminateThread: #595.)
        if known.is_none() {
            crate::kernel::terminate::note_handle(shared.pid, handle, id);
        }
    }
    let exported = matches!(object, Object::Process { .. } | Object::Thread { .. } | Object::RemoteThread { .. });
    shared.sync.objects.insert(handle, object);
    shared.last_error = 0;
    drop(shared);
    if exported {
        // For another process to duplicate out of this one (#1429).
        crate::win32::ipc::export(ctx, handle);
    }
    handle
}

/// The kernel object (`kobj`) process `pid`'s event, mutex, semaphore or
/// waitable timer becomes when other processes share it (or another
/// handle of its own names it too: DuplicateHandle, #306).
fn kernel_object(pid: u32, object: &Object) -> Option<crate::win32::kobj::Object> {
    use crate::win32::kobj::Object as Kernel;
    Some(match *object {
        Object::Event { manual, signaled } => Kernel::Event { manual, signaled },
        Object::Mutex { owner, count, abandoned } => Kernel::Mutex { owner, owner_pid: if owner != 0 { pid } else { 0 }, count, abandoned },
        Object::Semaphore { count, max } => Kernel::Semaphore { count, max },
        Object::Timer { manual, due, period } => Kernel::Timer { manual, due, period },
        _ => return None,
    })
}

/// CreateEvent, CreateMutex or CreateSemaphore with a name: a handle to
/// the session's object of that name (0 when another kind of object has
/// it, ERROR_INVALID_HANDLE). None for objects that have no names here.
fn create_named(ctx: &ApiContext, name: &str, object: &Object) -> Option<u32> {
    let pid = ctx.shared.borrow().pid;
    let kernel = kernel_object(pid, object)?;
    let key = crate::win32::kobj::object_name_for(ctx, name);
    let all = kernel.all_access();
    let made = crate::win32::kobj::with(|k| k.create_sync(pid, &key, kernel));
    // One that was there is opened with all access, if the caller's
    // AppContainer (if any) is let; one made here grants an AppContainer
    // that made it its package (#421).
    let made = match made {
        Ok((handle, true)) if !crate::win32::kobj::may_open(ctx, &key, handle, all) => {
            crate::win32::kobj::with(|k| k.close(pid, handle));
            Err(5) // ERROR_ACCESS_DENIED
        }
        // A new one, where the namespace's directory lets the caller's
        // token make it (a sandbox's lockdown token may not, #441).
        Ok((handle, false)) if !crate::win32::kobj::may_create_named(ctx, &key) => {
            crate::win32::kobj::with(|k| k.close(pid, handle));
            Err(5) // ERROR_ACCESS_DENIED
        }
        Ok((handle, false)) => {
            crate::win32::kobj::secure_default(ctx, &key, handle);
            Ok((handle, false))
        }
        other => other,
    };
    let mut shared = ctx.shared.borrow_mut();
    Some(match made {
        Ok((handle, existed)) => {
            shared.sync.shared.insert(handle, pid);
            shared.last_error = if existed { ERROR_ALREADY_EXISTS } else { 0 };
            handle
        }
        Err(code) => {
            shared.last_error = code;
            0
        }
    })
}

/// A named object just made as `handle` with SECURITY_ATTRIBUTES at
/// `attributes`: its descriptor's DACL is the object's (#421). Nothing
/// for one that was there already or has no name.
pub(super) fn secure_created(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, attributes: u64) {
    let (named, existed, pid) = {
        let shared = ctx.shared.borrow();
        (shared.sync.shared.contains_key(&handle), shared.last_error == ERROR_ALREADY_EXISTS, shared.pid)
    };
    if handle == 0 || attributes == 0 || !named || existed {
        return;
    }
    if let Some(id) = crate::win32::kobj::with(|k| k.object_id(pid, handle)) {
        crate::win32::security::api::secure_new_object(ctx, memory, crate::win32::security::object_acl::Object::Kernel(id), attributes);
    }
}

/// OpenEvent, OpenMutex, OpenSemaphore: a handle to the session's object
/// of that name, if it is of `kind` (else 0: ERROR_FILE_NOT_FOUND, or
/// ERROR_INVALID_HANDLE for another kind's name).
pub(super) fn open(ctx: &ApiContext, name: Option<String>, kind: ObjectKind, desired: u32) -> u32 {
    let pid = ctx.shared.borrow().pid;
    let opened = match name.map(|name| crate::win32::kobj::object_key_to_open(ctx, &name)) {
        Some(key) => crate::win32::kobj::with(|k| k.open_sync(pid, &key, kind)).and_then(|handle| {
            // What the object's DACL and label give the caller (#421, #438).
            if crate::win32::kobj::may_open(ctx, &key, handle, desired) {
                Ok(handle)
            } else {
                crate::win32::kobj::with(|k| k.close(pid, handle));
                Err(5) // ERROR_ACCESS_DENIED
            }
        }),
        None => Err(87), // ERROR_INVALID_PARAMETER
    };
    let mut shared = ctx.shared.borrow_mut();
    match opened {
        Ok(handle) => {
            shared.sync.shared.insert(handle, pid);
            handle
        }
        Err(code) => {
            shared.last_error = code;
            0
        }
    }
}

/// Share this process's event, mutex or semaphore `handle` with other
/// processes (before `DuplicateHandle` gives one of them a handle to it):
/// its state moves to `kobj`, where every process's waits, sets and
/// releases see it (#291). Whether it is one of these.
pub fn share(ctx: &ApiContext, handle: u32) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let pid = shared.pid;
    if shared.sync.shared.contains_key(&handle) {
        return true;
    }
    let Some(kernel) = shared.sync.objects.get(&handle).and_then(|object| kernel_object(pid, object)) else {
        return false;
    };
    let timer = matches!(kernel, crate::win32::kobj::Object::Timer { .. });
    let id = crate::win32::kobj::with(|k| {
        k.share(pid, handle, kernel);
        k.object_id(pid, handle)
    });
    shared.sync.objects.remove(&handle);
    shared.sync.shared.insert(handle, pid);
    if let (true, Some(id)) = (timer, id) {
        // Its completion routine is the timer's, whichever handle it is
        // reached by from now on (#330).
        use crate::win32::apc::TimerKey;
        shared.sync.apcs.rekey(TimerKey::Own(handle), TimerKey::Shared(id), 0);
    }
    drop(shared);
    // And its access, for the processes it goes to (#1380).
    super::access::move_to_kept(ctx, handle);
    // The waits under way on it are other processes' to end too (#2632).
    super::settle::now_shared(ctx, handle);
    true
}

/// The timer `handle` names, for its completion routine (#330), with a
/// shared timer's setting now (`kobj::Kernel::timer_setting`).
pub fn timer_key(ctx: &ApiContext, handle: u32) -> Option<(crate::win32::apc::TimerKey, u64)> {
    use crate::win32::apc::TimerKey;
    adopt(ctx, handle);
    let shared = ctx.shared.borrow();
    if shared.sync.closed.contains(&handle) {
        return None;
    }
    if let Some(&pid) = shared.sync.shared.get(&handle) {
        return crate::win32::kobj::with(|k| {
            let id = k.object_id(pid, handle)?;
            Some((TimerKey::Shared(id), k.timer_setting(id)?))
        });
    }
    matches!(shared.sync.objects.get(&handle), Some(Object::Timer { .. })).then_some((TimerKey::Own(handle), 0))
}

/// SetWaitableTimer's completion routine (0: none) through `handle`, by
/// `thread`, due in `delay` ms, then every `period`: the timer's, after
/// `set_timer` set it (#330).
pub fn set_timer_routine(ctx: &ApiContext, handle: u32, thread: u32, routine: u64, argument: u64, delay: u64, period: u64) {
    let Some((key, setting)) = timer_key(ctx, handle) else {
        return;
    };
    let mut shared = ctx.shared.borrow_mut();
    let now = shared.ticks();
    shared.sync.apcs.set(key, setting, thread, routine, argument, now, delay, period);
}

/// CancelWaitableTimer through `handle`: the timer's routine makes no
/// more calls, whichever handle set it (#330).
pub fn cancel_timer_routine(ctx: &ApiContext, handle: u32) {
    if let Some((key, _)) = timer_key(ctx, handle) {
        ctx.shared.borrow_mut().sync.apcs.cancel(key);
    }
}

/// SECURITY_ATTRIBUTES.bInheritHandle of `attributes` (none: FALSE).
pub fn inherits(memory: &mut dyn GuestMemory, attributes: impl Into<u64>) -> bool {
    // (A whole address: a 64-bit program's may be above 4 GiB, #1919.)
    let attributes = attributes.into();
    let at = if memory.ptr_size() == 8 { 16 } else { 8 };
    attributes != 0 && crate::win32::GuestMemoryAt::read_u32_at(memory, attributes + at).unwrap_or(0) != 0
}

/// A handle CreateEvent/Mutex/Semaphore or OpenEvent/Mutex/Semaphore
/// gave, inheritable when `inherit` says (SECURITY_ATTRIBUTES'
/// bInheritHandle, the Open calls' bInheritHandle): the object is shared
/// (`share`) and the handle marked in `kobj`, as SetHandleInformation's
/// HANDLE_FLAG_INHERIT does, so a child started with bInheritHandles has
/// it at the same number (#296).
pub(super) fn inheritable(ctx: &ApiContext, handle: u32, inherit: bool) -> u32 {
    if handle != 0 && inherit && share(ctx, handle) {
        let pid = ctx.shared.borrow().pid;
        crate::win32::kobj::with(|k| k.set_inheritable(pid, handle, true));
    }
    handle
}

/// Take in a handle to an event, mutex or semaphore another process
/// shared with this one (when it is first used), or to a process another
/// process gave this one (#1403: signalled when that process ends).
pub(crate) fn adopt(ctx: &ApiContext, handle: u32) {
    let pid = {
        let shared = ctx.shared.borrow();
        if shared.sync.objects.contains_key(&handle) || shared.sync.shared.contains_key(&handle) || handle < crate::win32::kobj::FIRST_HANDLE {
            return;
        }
        shared.pid
    };
    if crate::win32::kobj::with(|k| k.waitable(pid, handle)) {
        ctx.shared.borrow_mut().sync.shared.insert(handle, pid);
    }
}

/// Whether `handle` is signalled for thread `thread`. Handles that are not
/// synchronisation objects (files) count as signalled, a pipe's as its
/// end's event says (`ipc::file_event`, #2490); a wait has
/// refused the values that are no handle and the kinds Windows refuses
/// (`refuse`, #1373), and keeps those never signalled in `Wait::never`.
pub(super) fn signaled(sync: &SyncState, handle: u32, thread: u32) -> bool {
    if let Some(&pid) = sync.shared.get(&handle) {
        return crate::win32::kobj::with(|k| k.sync_signaled(pid, handle, thread)).unwrap_or(true);
    }
    if let Some(pid) = sync.files.pipe_of(handle) {
        return crate::win32::kobj::with(|k| k.pipe_signaled(pid, handle)).unwrap_or(true);
    }
    local_signaled(sync, handle, thread)
}

/// Whether this process's own object `handle` is signalled for `thread`.
pub(super) fn local_signaled(sync: &SyncState, handle: u32, thread: u32) -> bool {
    match sync.objects.get(&handle) {
        Some(Object::Event { signaled, .. }) => *signaled,
        Some(Object::Mutex { owner, .. }) => *owner == 0 || *owner == thread,
        Some(Object::Semaphore { count, .. }) => *count > 0,
        Some(Object::Thread { exit, .. }) | Some(Object::Process { exit, .. }) => exit.is_some(),
        Some(Object::RemoteThread { id, .. }) => !crate::win32::tid::alive(*id),
        Some(Object::Timer { due, .. }) => due.is_some_and(|due| due <= sync.now),
        // The pseudo handles of the current process and thread: both are
        // running, so a wait on one is never over (#1363).
        None if handle == 0xFFFF_FFFF || handle == 0xFFFF_FFFE => false,
        // A leaf's handle waited on as its file object (a socket, #1552).
        None => sync.files.signalled_of(handle).unwrap_or(true),
    }
}

/// Whether `handle` is signalled for a wait: a console's input while input
/// waits in it (`Wait::inputs`), any other handle as `signaled` says.
pub(super) fn signaled_in(sync: &SyncState, wait: &Wait, handle: u32, thread: u32) -> bool {
    match wait.inputs.iter().find(|(h, _)| *h == handle) {
        Some(&(_, console)) => crate::win32::dlls::registry::console().input_waiting(console),
        None if wait.never.contains(&handle) => false,
        None => signaled(sync, handle, thread),
    }
}

/// Take what a satisfied wait takes (an auto-reset event, a mutex, a
/// semaphore count); a shared object in `kernel`, which the caller holds
/// locked. Whether it was a mutex its owner had abandoned.
pub(super) fn acquire(sync: &mut SyncState, kernel: Option<&mut crate::win32::kobj::Kernel>, handle: u32, thread: u32) -> bool {
    if let (Some(&pid), Some(kernel)) = (sync.shared.get(&handle), kernel) {
        return kernel.sync_take(pid, handle, thread);
    }
    match sync.objects.get_mut(&handle) {
        Some(Object::Event { manual: false, signaled }) => *signaled = false,
        Some(Object::Mutex { owner, count, abandoned }) => {
            *owner = thread;
            *count += 1;
            return std::mem::replace(abandoned, false);
        }
        Some(Object::Semaphore { count, .. }) => *count -= 1,
        Some(Object::Timer { manual: false, due, period }) => {
            *due = (*period > 0).then(|| due.unwrap_or(0).max(0) + *period);
        }
        _ => {}
    }
    false
}
/// CreateWaitableTimer(Ex): a timer not yet set. One with a name is the
/// session's (`kobj`), as a named event is; inheritable as
/// SECURITY_ATTRIBUTES' bInheritHandle says (shared, so that the child's
/// handle names the same timer, #306).
pub fn create_timer(ctx: &ApiContext, manual: bool, name: Option<String>, inherit: bool) -> u32 {
    let handle = create(ctx, name, Object::Timer { manual, due: None, period: 0 });
    inheritable(ctx, handle, inherit)
}

/// The name a CreateWaitableTimer or OpenWaitableTimer call gives at `va`.
/// (At the whole address: a 64-bit program's name may be above 4 GiB,
/// #2007.)
pub fn timer_name(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Option<String> {
    if va == 0 {
        return None;
    }
    let name = crate::win32::ipc::name_in(memory, va, wide);
    // (An empty name is no name.)
    (!name.is_empty()).then_some(name)
}

/// OpenWaitableTimer: a handle to the session's timer of that name.
pub fn open_timer(ctx: &ApiContext, name: Option<String>, inherit: bool) -> u32 {
    let handle = open(ctx, name, ObjectKind::Timer, 0x1F_0003);
    inheritable(ctx, handle, inherit)
}

/// SetWaitableTimer: due in `delay` milliseconds, then every `period`.
pub fn set_timer(ctx: &ApiContext, handle: u32, delay: u64, period: u64) -> bool {
    adopt(ctx, handle);
    // (It came due, and its waiters have yet to look, #2632.)
    super::settle::signalled(ctx, handle);
    let mut shared = ctx.shared.borrow_mut();
    let now = shared.ticks();
    if let Some(&pid) = shared.sync.shared.get(&handle) {
        return crate::win32::kobj::with(|k| k.set_timer(pid, handle, Some(now + delay), period));
    }
    match shared.sync.objects.get_mut(&handle) {
        Some(Object::Timer { due, period: every, .. }) => {
            *due = Some(now + delay);
            *every = period;
        }
        _ => return false,
    }
    // Its waiters sleep until the due time they saw, or with none for
    // good: they look at the new one (#2323; a shared timer's in
    // `Kernel::set_timer`).
    drop(shared);
    wake_handle(ctx, handle);
    true
}

/// CancelWaitableTimer (NtCancelTimer): a timer that has not fired yet
/// stops; one that fired stays signalled, as it was, and fires no more
/// (`msys1894.c timer`: "fired then cancelled: state 1", its wait ends at
/// once; #1894).
pub fn cancel_timer(ctx: &ApiContext, handle: u32) -> bool {
    adopt(ctx, handle);
    let mut shared = ctx.shared.borrow_mut();
    let now = shared.ticks();
    let kept = |due: Option<u64>| due.filter(|&due| due <= now);
    if let Some(&pid) = shared.sync.shared.get(&handle) {
        return crate::win32::kobj::with(|k| {
            let due = kept(k.timer_due(pid, handle));
            k.set_timer(pid, handle, due, 0)
        });
    }
    match shared.sync.objects.get_mut(&handle) {
        Some(Object::Timer { due, period, .. }) => {
            *due = kept(*due);
            *period = 0;
            true
        }
        _ => false,
    }
}

/// NtQueryTimer of timer `handle`: whether it is signalled, and while it
/// runs (set, not yet fired) how many ms are left. None: no timer.
pub fn timer_state(ctx: &ApiContext, handle: u32) -> Option<(bool, Option<u64>)> {
    timer_key(ctx, handle)?;
    let shared = ctx.shared.borrow();
    let now = shared.ticks();
    let due = match shared.sync.shared.get(&handle) {
        Some(&pid) => crate::win32::kobj::with(|k| k.timer_due(pid, handle)),
        None => match shared.sync.objects.get(&handle) {
            Some(Object::Timer { due, .. }) => *due,
            _ => None,
        },
    };
    Some(match due {
        Some(due) if due > now => (false, Some(due - now)),
        Some(_) => (true, None),
        None => (false, None),
    })
}

/// The index of the handle that ends the wait (any; or 0 when all are
/// signalled for a wait on all), taking it; with whether a mutex it took
/// had been abandoned (WAIT_ABANDONED).
pub(super) fn try_wait(sync: &mut SyncState, wait: &Wait, thread: u32) -> Option<(u32, bool)> {
    if wait.handles.is_empty() {
        return None;
    }
    debug_assert!(wait.ended.is_none(), "over already");
    // Consoles' input is looked at first (not under the kernel objects'
    // lock).
    let inputs: Vec<(u32, bool)> = wait.inputs.iter().map(|&(h, console)| (h, crate::win32::dlls::registry::console().input_waiting(console))).collect();
    if wait.handles.iter().any(|h| sync.shared.contains_key(h) || sync.files.pipe_of(*h).is_some()) {
        // Objects shared with other processes are looked at and taken
        // under one lock: another process cannot take one in between.
        // (Under that lock too it is said whether the wait is over: by
        // another process before this look, or by this one; if by
        // neither, who signals one of them ends it, #2632.)
        crate::win32::kobj::with(|k| {
            let Some(under_way) = &wait.shared else { return take_if_set(sync, Some(k), wait, &inputs, thread) };
            if let Some(result) = under_way.result() {
                return Some(result);
            }
            let over = take_if_set(sync, Some(&mut *k), wait, &inputs, thread);
            match over {
                Some(_) => under_way.over(k),
                None => k.file(under_way, |handle| sync.shared.contains_key(&handle)),
            }
            over
        })
    } else {
        // This process's own: no lock but its own (VLC's threads wait
        // here thousands of times a second).
        take_if_set(sync, None, wait, &inputs, thread)
    }
}

fn take_if_set(sync: &mut SyncState, mut kernel: Option<&mut crate::win32::kobj::Kernel>, wait: &Wait, inputs: &[(u32, bool)], thread: u32) -> Option<(u32, bool)> {
    let set = |sync: &SyncState, kernel: Option<&crate::win32::kobj::Kernel>, handle: u32| {
        if let Some(&(_, waiting)) = inputs.iter().find(|(h, _)| *h == handle) {
            return waiting;
        }
        if wait.never.contains(&handle) {
            return false;
        }
        match (sync.shared.get(&handle), kernel) {
            (Some(&pid), Some(kernel)) => kernel.sync_signaled(pid, handle, thread).unwrap_or(true),
            (None, Some(kernel)) if sync.files.pipe_of(handle).is_some() => sync.files.pipe_of(handle).and_then(|pid| kernel.pipe_signaled(pid, handle)).unwrap_or(true),
            _ => local_signaled(sync, handle, thread),
        }
    };
    if wait.all {
        if !wait.handles.iter().all(|&h| set(sync, kernel.as_deref(), h)) {
            return None;
        }
        let mut abandoned = None;
        for (index, &handle) in wait.handles.iter().enumerate() {
            if acquire(sync, kernel.as_deref_mut(), handle, thread) && abandoned.is_none() {
                abandoned = Some(index as u32);
            }
        }
        return Some(abandoned.map_or((0, false), |index| (index, true)));
    }
    let index = wait.handles.iter().position(|&h| set(sync, kernel.as_deref(), h))?;
    let abandoned = acquire(sync, kernel, wait.handles[index], thread);
    Some((index as u32, abandoned))
}

/// Wake the threads of this process waiting for `key` (kobj::KEY_*).
pub fn wake_key(ctx: &ApiContext, key: u64) {
    use crate::win32::kobj::KEY_APC;
    let pid = {
        let shared = ctx.shared.borrow();
        if key >> 56 == KEY_APC >> 56 {
            super::settle::called(&shared.sync, (key ^ KEY_APC) as u32, true);
        }
        shared.pid
    };
    crate::win32::kobj::wake(pid, key);
}

/// Object `handle` may have been signalled: end the waits it ends
/// (`settle`), and wake the threads waiting on it.
pub fn wake_handle(ctx: &ApiContext, handle: u32) {
    super::settle::signalled(ctx, handle);
    wake_key(ctx, crate::win32::kobj::KEY_HANDLE | handle as u64);
}

/// Signal an event and wake its waiters.
pub fn signal(ctx: &ApiContext, handle: u32) {
    set_event(&mut ctx.shared.borrow_mut().sync, handle);
    wake_handle(ctx, handle);
}

/// Signal an event (another part of the subsystem finished something a
/// thread may wait for).
pub fn set_event(sync: &mut SyncState, handle: u32) {
    if let Some(&pid) = sync.shared.get(&handle) {
        // (Its waiters in every process are woken.)
        crate::win32::kobj::with(|k| k.set_event(pid, handle, true));
        return;
    }
    if let Some(Object::Event { signaled, .. }) = sync.objects.get_mut(&handle) {
        *signaled = true;
    }
}

/// Unset an event (an overlapped operation starting: Windows resets its
/// OVERLAPPED's event first, so a wait on it is for this operation).
pub fn reset_event(sync: &mut SyncState, handle: u32) {
    if let Some(&pid) = sync.shared.get(&handle) {
        crate::win32::kobj::with(|k| k.set_event(pid, handle, false));
        return;
    }
    if let Some(Object::Event { signaled, .. }) = sync.objects.get_mut(&handle) {
        *signaled = false;
    }
}

/// Whether an event is set (an OVERLAPPED's that the program set itself,
/// #1913); not an event: false.
pub fn event_is_set(sync: &SyncState, handle: u32) -> bool {
    if let Some(&pid) = sync.shared.get(&handle) {
        return crate::win32::kobj::with(|k| matches!(k.get(pid, handle), Some(crate::win32::kobj::Object::Event { signaled: true, .. })));
    }
    matches!(sync.objects.get(&handle), Some(Object::Event { signaled: true, .. }))
}

/// An event's (manual reset, signalled), as NtQueryEvent tells them
/// (#2210); not an event: None.
pub fn event_state(sync: &SyncState, handle: u32) -> Option<(bool, bool)> {
    if let Some(&pid) = sync.shared.get(&handle) {
        return crate::win32::kobj::with(|k| match k.get(pid, handle) {
            Some(crate::win32::kobj::Object::Event { manual, signaled }) => Some((*manual, *signaled)),
            _ => None,
        });
    }
    match sync.objects.get(&handle) {
        Some(Object::Event { manual, signaled }) => Some((*manual, *signaled)),
        _ => None,
    }
}

/// A mutex as NtQueryMutant tells it (#2370).
pub struct MutexState {
    /// The thread that holds it and that thread's process; 0: free.
    pub owner: u32,
    pub owner_pid: u32,
    /// How many times its owner took it.
    pub count: u32,
    /// Its owner ended holding it, and no wait took it since.
    pub abandoned: bool,
}

/// The mutex behind this process's `handle`; not a mutex: None.
pub fn mutex_state(ctx: &ApiContext, handle: u32) -> Option<MutexState> {
    let shared = ctx.shared.borrow();
    if let Some(&Object::Mutex { owner, count, abandoned }) = shared.sync.objects.get(&handle) {
        return Some(MutexState { owner, owner_pid: if owner != 0 { shared.pid } else { 0 }, count, abandoned });
    }
    // (A shared one: also a copy DuplicateHandle made here, which this
    // process has not used yet.)
    let pid = shared.sync.shared.get(&handle).copied().unwrap_or(shared.pid);
    crate::win32::kobj::with(|k| match k.get(pid, handle) {
        Some(&crate::win32::kobj::Object::Mutex { owner, owner_pid, count, abandoned }) => Some(MutexState { owner, owner_pid, count, abandoned }),
        _ => None,
    })
}

/// A semaphore's (count, maximum), as NtQuerySemaphore tells them
/// (#2370); not a semaphore: None.
pub fn semaphore_state(ctx: &ApiContext, handle: u32) -> Option<(u32, u32)> {
    let shared = ctx.shared.borrow();
    if let Some(&Object::Semaphore { count, max }) = shared.sync.objects.get(&handle) {
        return Some((count, max));
    }
    let pid = shared.sync.shared.get(&handle).copied().unwrap_or(shared.pid);
    crate::win32::kobj::with(|k| match k.get(pid, handle) {
        Some(&crate::win32::kobj::Object::Semaphore { count, max }) => Some((count, max)),
        _ => None,
    })
}

/// The process a process handle of this process names (not a started
/// program's thread handle: on Windows GetProcessId of one fails, #1327).
pub fn process_id(ctx: &ApiContext, handle: u32) -> Option<u32> {
    match ctx.shared.borrow().sync.objects.get(&handle) {
        Some(Object::Process { pid, thread: None, .. }) => return Some(*pid),
        Some(Object::Process { thread: Some(_), .. }) => return None,
        _ => {}
    }
    let me = ctx.shared.borrow().pid;
    crate::win32::kobj::with(|k| match k.get(me, handle) {
        Some(crate::win32::kobj::Object::Process { pid }) => Some(*pid),
        _ => None,
    })
}

/// How a child sees this process's own process or thread handle
/// `handle` when it inherits it (#299): the same process, the same thread
/// (of this process, to the child another's). None for what is no
/// process or thread handle (events, mutexes and semaphores are inherited
/// through `kobj`, #296).
pub fn handed_down(ctx: &ApiContext, handle: u32) -> Option<Object> {
    let shared = ctx.shared.borrow();
    Some(match *shared.sync.objects.get(&handle)? {
        Object::Process { pid, exit, thread } => Object::Process { pid, exit, thread },
        Object::Thread { id, .. } => Object::RemoteThread { id, pid: shared.pid },
        Object::RemoteThread { id, pid } => Object::RemoteThread { id, pid },
        _ => return None,
    })
}

/// DuplicateHandle of this process's own process or thread handle within
/// the process: a new handle to the same process or thread, whose close
/// leaves the source as it was (#300). None for other objects.
pub fn duplicate_own(ctx: &ApiContext, handle: u32) -> Option<u32> {
    let object = match ctx.shared.borrow().sync.objects.get(&handle)? {
        object @ (Object::Process { .. } | Object::Thread { .. } | Object::RemoteThread { .. }) => object.clone(),
        _ => return None,
    };
    Some(create(ctx, None, object))
}

/// A handle to another process (OpenProcess).
pub fn open_process(ctx: &ApiContext, pid: u32) -> u32 {
    create(ctx, None, Object::Process { pid, exit: None, thread: None })
}
