//! Thread handles, thread-local storage, and threads ended, suspended and stopped by others.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Whether thread `id` has ended.
/// A new handle to thread `id` of this process (DuplicateHandle of a
/// thread's handle, or of GetCurrentThread's pseudo handle): signalled
/// when the thread ends, as each of its handles is.
pub fn new_thread_handle(ctx: &ApiContext, id: u32) -> u32 {
    let exit = ctx.shared.borrow().sync.threads.get(&id).copied().flatten();
    create(ctx, None, Object::Thread { id, exit })
}

/// Take in a handle `handle` to thread `id` of process `owner` another
/// process gave this one (#1400: kept in `kobj`, with its access, which
/// stays there): from now on a thread handle of this process's own, one
/// of its own threads' or another process's (as OpenThread makes them).
/// One a wait already took in as `kobj`'s stays so.
pub fn take_in_thread(ctx: &ApiContext, handle: u32, id: u32, owner: u32) {
    let mut shared = ctx.shared.borrow_mut();
    if shared.sync.has(handle) {
        return;
    }
    let object = if owner == shared.pid {
        // (As `create` notes a thread handle of its own.)
        let exit = *shared.sync.threads.entry(id).or_insert(None);
        if exit.is_none() {
            crate::kernel::terminate::note_handle(shared.pid, handle, id);
        }
        Object::Thread { id, exit }
    } else {
        Object::RemoteThread { id, pid: owner }
    };
    shared.sync.objects.insert(handle, object);
    let pid = shared.pid;
    drop(shared);
    // (One given without THREAD_TERMINATE ends no thread, #1364.)
    if super::access::denies(ctx, handle, super::access::THREAD_TERMINATE) {
        crate::kernel::terminate::forget_handle(pid, handle);
    }
}

/// A thread handle `handle` of this process names (not the pseudo
/// handle): its thread and that thread's process (#1400).
pub fn thread_and_process(ctx: &ApiContext, handle: u32) -> Option<(u32, u32)> {
    let shared = ctx.shared.borrow();
    match shared.sync.objects.get(&handle)? {
        &Object::Thread { id, .. } => Some((id, shared.pid)),
        &Object::RemoteThread { id, pid } | &Object::Process { pid, thread: Some(id), .. } => Some((id, pid)),
        _ => None,
    }
}

/// The thread a handle of this process names, if it is a thread's (not
/// the pseudo handle).
pub fn thread_of_handle(ctx: &ApiContext, handle: u32) -> Option<u32> {
    match ctx.shared.borrow().sync.objects.get(&handle) {
        Some(Object::Thread { id, .. }) => Some(*id),
        _ => None,
    }
}

/// The thread a TerminateThread call names (#582).
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Terminate {
    /// The calling thread itself.
    Running,
    /// Another thread of this process.
    Other(u32),
    /// A thread of another process (OpenThread): (thread, process).
    Remote(u32, u32),
    /// The first thread of a program this process started.
    FirstOf(u32),
    /// A thread that has ended already (nothing to do: success).
    Ended,
    /// No thread's handle.
    NoThread,
}

pub(super) fn terminate_target(ctx: &ApiContext, running: u32, handle: u32) -> Terminate {
    if handle == 0xFFFF_FFFE {
        return Terminate::Running;
    }
    match ctx.shared.borrow().sync.objects.get(&handle) {
        Some(Object::Thread { exit: Some(_), .. }) | Some(Object::Process { exit: Some(_), .. }) => Terminate::Ended,
        Some(&Object::Thread { id, .. }) if id == running => Terminate::Running,
        Some(&Object::Thread { id, .. }) => Terminate::Other(id),
        Some(&Object::RemoteThread { id, .. }) if !crate::win32::tid::alive(id) => Terminate::Ended,
        Some(&Object::RemoteThread { id, pid }) => Terminate::Remote(id, pid),
        Some(&Object::Process { pid, .. }) if pid == ctx.shared.borrow().pid => Terminate::NoThread,
        Some(&Object::Process { pid, .. }) if crate::win32::kobj::exit_code(pid).is_some() => Terminate::Ended,
        Some(&Object::Process { pid, .. }) => Terminate::FirstOf(pid),
        _ => Terminate::NoThread,
    }
}

/// Whether `id`, a thread of this process a handle was made for, ended
/// (whether or not a handle to it is still open).
pub fn thread_ended(ctx: &ApiContext, id: u32) -> bool {
    matches!(ctx.shared.borrow().sync.threads.get(&id), Some(Some(_)))
}

pub(super) fn section_free(memory: &mut dyn GuestMemory, section: u64, thread: u32) -> bool {
    use crate::win32::GuestMemoryAt;
    let owner = memory.read_u32_at(section + u64::from(crate::win32::native::CS_OWNER)).unwrap_or(0);
    owner == 0 || owner == thread
}

pub(super) fn messages_waiting(ctx: &ApiContext, thread: u32) -> bool {
    // A low-level hook of its own that input waits for (#803).
    if crate::win32::llhook::waits_for(ctx.shared.borrow().pid, thread) {
        return true;
    }
    // What other processes sent or posted this one's windows, and the
    // raw input made for it (its WM_INPUT messages: what came before
    // the wait's interest had no one to wake, #2319).
    crate::win32::xmsg::take(ctx);
    crate::win32::rawinput::take_delivered(ctx);
    // The frame sizes or work area another process SET (#2374).
    if crate::win32::user::refit_waits_for(ctx, thread) {
        return true;
    }
    let shared = ctx.shared.borrow();
    let now = shared.ticks();
    crate::win32::user::messages_for(&shared.gui, now, thread)
}

/// [`messages_waiting`], for a GetMessage call with this filter.
pub(super) fn messages_waiting_for(ctx: &ApiContext, thread: u32, filter: crate::win32::user::MessageFilter) -> bool {
    // A low-level hook of its own that input waits for (#803).
    if crate::win32::llhook::waits_for(ctx.shared.borrow().pid, thread) {
        return true;
    }
    crate::win32::xmsg::take(ctx);
    crate::win32::rawinput::take_delivered(ctx);
    if crate::win32::user::refit_waits_for(ctx, thread) {
        return true;
    }
    let shared = ctx.shared.borrow();
    let now = shared.ticks();
    crate::win32::user::messages_for_filter(&shared.gui, now, thread, filter)
}

/// Where a 32-bit thread's TEB holds its first 64 TLS slots (`TlsSlots`,
/// fs:[0xE10]).
pub const TEB32_TLS_SLOTS: u32 = crate::kernel::layout::TIB32_TLS_SLOTS as u32;

/// A 32-bit thread's TLS value set, copied into its TEB as well: Windows
/// keeps it there, and code reads it there without calling TlsGetValue.
/// The .NET Framework's 32-bit runtime (clr.dll) rewrites its own
/// `GetThread` into `mov eax, fs:[0xE10 + 4 * index]; ret` once it has
/// its TLS index (#444); with the slot left empty there, it found no
/// thread and crashed. The value of record stays the subsystem's.
pub fn tls32_mirror(ctx: &ApiContext, memory: &mut dyn GuestMemory, index: u32, value: u32) {
    use crate::win32::native::TLS_SLOTS;
    let teb = memory.current_tib();
    if memory.ptr_size() != 4 || index >= TLS_SLOTS || teb == 0 {
        return;
    }
    let _ = memory.write_u32(teb + TEB32_TLS_SLOTS + index * 4, value);
    let thread = memory.current_thread();
    ctx.shared.borrow_mut().sync.tebs.insert(thread, teb);
}

/// A 32-bit TLS slot given out or given back: empty in every thread's TEB
/// that holds values ([`tls32_mirror`]).
pub fn tls32_clear(ctx: &ApiContext, memory: &mut dyn GuestMemory, index: u32) {
    use crate::win32::native::TLS_SLOTS;
    if memory.ptr_size() != 4 || index >= TLS_SLOTS {
        return;
    }
    let tebs: Vec<u32> = ctx.shared.borrow().sync.tebs.values().copied().chain([memory.current_tib()]).filter(|&teb| teb != 0).collect();
    for teb in tebs {
        let _ = memory.write_u32(teb + TEB32_TLS_SLOTS + index * 4, 0);
    }
}

/// Thread-local storage of a 64-bit process: in each thread's TEB, where
/// the program's own TlsGetValue and TlsSetValue keep it (native.rs).
/// `teb` is the calling thread's.
pub fn tls64(ctx: &ApiContext, memory: &mut dyn GuestMemory, teb: u32, name: &str, args: &crate::kernel::syscall::Args) -> Option<ApiOutcome> {
    use crate::win32::native::{TEB_TLS_SLOTS, TLS_SLOTS};
    let count = args.len();
    let index = args.wide(0) as u32;
    let slot = |teb: u32| (index < TLS_SLOTS).then(|| teb + TEB_TLS_SLOTS + index * 8);
    let invalid = || {
        ctx.shared.borrow_mut().last_error = 87; // ERROR_INVALID_PARAMETER
        Some(ApiOutcome::new(0, count))
    };
    match name {
        "TlsGetValue" | "FlsGetValue" => {
            let Some(at) = slot(teb) else { return invalid() };
            let value = memory.read_u64(at).unwrap_or(0);
            ctx.shared.borrow_mut().last_error = 0;
            Some(ApiOutcome::wide(value, count))
        }
        // FlsGetValue2: the same without touching the last error.
        "FlsGetValue2" => Some(ApiOutcome::wide(slot(teb).map_or(0, |at| memory.read_u64(at).unwrap_or(0)), count)),
        "TlsSetValue" | "FlsSetValue" => {
            let Some(at) = slot(teb) else { return invalid() };
            let _ = memory.write_u64(at, args.wide(1));
            Some(ApiOutcome::new(1, count))
        }
        "TlsAlloc" | "FlsAlloc" => {
            let (index, tebs) = {
                let mut shared = ctx.shared.borrow_mut();
                let Some(index) = shared.tls_slots.iter().position(Option::is_none) else {
                    shared.last_error = 8; // ERROR_NOT_ENOUGH_MEMORY
                    return Some(ApiOutcome::new(u32::MAX, count));
                };
                shared.tls_slots[index] = Some(0);
                shared.last_error = 0;
                (index as u32, shared.sync.tebs.values().copied().chain([teb]).collect::<Vec<_>>())
            };
            // A new slot starts empty in every thread.
            for teb in tebs {
                let _ = memory.write_u64(teb + TEB_TLS_SLOTS + index * 8, 0);
            }
            // (A fiber-local slot: each fiber's values, `nt6::fiber`.)
            if name == "FlsAlloc" {
                crate::win32::nt6::fiber::fls_allocated(ctx, index, args.wide(0));
            }
            Some(ApiOutcome::new(index, count))
        }
        "TlsFree" | "FlsFree" => {
            let mut shared = ctx.shared.borrow_mut();
            match shared.tls_slots.get_mut(index as usize) {
                Some(slot @ Some(_)) => {
                    *slot = None;
                    drop(shared);
                    if name == "FlsFree" {
                        crate::win32::nt6::fiber::fls_freed(ctx, index);
                    }
                    Some(ApiOutcome::new(1, count))
                }
                _ => {
                    drop(shared);
                    invalid()
                }
            }
        }
        _ => None,
    }
}

/// Whether a thread is suspended (created suspended and not yet resumed,
/// or SuspendThread on it: #642).
pub fn thread_suspended(_ctx: &ApiContext, thread: u32) -> bool {
    crate::kernel::suspend::asked(thread)
}

/// ERROR_SIGNAL_REFUSED: SuspendThread on a thread whose count is at
/// MAXIMUM_SUSPEND_COUNT already (as Windows answers).
pub(super) const ERROR_SIGNAL_REFUSED: u32 = 156;
/// ERROR_ACCESS_DENIED: what Windows answers for a thread that has ended.
pub(super) const ERROR_ACCESS_DENIED: u32 = 5;

pub(super) fn suspend_refused(ctx: &ApiContext, count: usize) -> Option<ApiOutcome> {
    ctx.shared.borrow_mut().last_error = ERROR_SIGNAL_REFUSED;
    Some(ApiOutcome::new(u32::MAX, count))
}

/// SuspendThread or ResumeThread on a thread that has ended, as Windows
/// answers (scripts/windows-oracle/susp642.c): SuspendThread fails with
/// ERROR_ACCESS_DENIED, ResumeThread says 0 (not suspended) and leaves
/// the last error.
pub(super) fn thread_gone(ctx: &ApiContext, suspend: bool, count: usize) -> Option<ApiOutcome> {
    if !suspend {
        return Some(ApiOutcome::new(0, count));
    }
    ctx.shared.borrow_mut().last_error = ERROR_ACCESS_DENIED;
    Some(ApiOutcome::new(u32::MAX, count))
}

/// A wait thread `id` (of any process) is in looks again: it was
/// suspended or resumed (#642).
pub(super) fn wake_thread(ctx: &ApiContext, id: u32) {
    let pid = crate::win32::tid::process_of(id).unwrap_or_else(|| ctx.shared.borrow().pid);
    crate::win32::kobj::wake(pid, crate::win32::kobj::KEY_THREAD | u64::from(id));
    crate::win32::kobj::notify();
}

/// Thread `id`, whose suspend count was raised, is asked to stop (#642):
/// brought back to the kernel from its own code on a CPU of its own (the
/// runner's kick), and woken from a wait it is in (which then holds it).
/// A thread of another process (#1108): that process's CPUs are stopped
/// for it to look (the headless runner's interrupt; the bare-metal
/// kernel's CPUs look at each timer tick).
pub fn ask_to_stop(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32) {
    let me = ctx.shared.borrow().pid;
    match crate::win32::tid::process_of(id) {
        Some(owner) if owner != me => crate::kernel::memory::interrupt_process(owner),
        _ => memory.kick_thread(id),
    }
    wake_thread(ctx, id);
}

/// Thread `id` goes on unless it is still suspended (#642): one of the
/// stops [`ask_to_stop`] asked for is over.
pub fn let_go(ctx: &ApiContext, id: u32) {
    if crate::kernel::suspend::resume(id) == 1 {
        wake_thread(ctx, id);
    }
}

/// How long GetThreadContext waits for a thread asked to stop to have
/// stopped (#642): a thread in its own code stops within a tick; one in a
/// call that does not wait, as the call returns.
const STOP_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// The registers of thread `id`, asked to stop, once it has (#642), or of
/// a thread off the CPU or in a call (#508); None when it has not stopped
/// within [`STOP_WAIT`]. Waits without the process's lock.
fn wait_stopped(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32) -> Option<crate::kernel::memory::FullRegisters> {
    let began = std::time::Instant::now();
    let mut asked = began;
    loop {
        if let Some(full) = memory.thread_registers(id) {
            return Some(full);
        }
        // (Only a thread on a CPU of its own can still be on its way to
        // stopping: taking turns, the others are off the CPU or under
        // the running one, read above.)
        if !crate::kernel::suspend::asked(id) || !memory.others_running() || began.elapsed() >= STOP_WAIT {
            return None;
        }
        if asked.elapsed() >= std::time::Duration::from_millis(50) {
            asked = std::time::Instant::now();
            ask_to_stop(ctx, memory, id);
        }
        crate::kernel::lock::unlocked(|| crate::win32::kobj::park(std::time::Duration::from_millis(1)));
    }
}

/// Thread `id`'s registers as GetThreadContext gives them (#508, #642):
/// off the CPU or in a call, as [`GuestMemory::thread_registers`] reads
/// them; suspended on a CPU of its own, those it stopped with, once it
/// has stopped (waited for, as Windows' GetThreadContext waits). A thread
/// running its own code on a CPU of its own is stopped for the read and
/// goes on, as on Windows (where the read is a kernel APC to it). Not
/// the running thread's.
pub fn stopped_registers(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32) -> Option<crate::kernel::memory::FullRegisters> {
    // Created suspended and not run yet (#2348).
    if let Some(full) = super::unstarted::registers(ctx, memory, id) {
        return Some(full);
    }
    // In a wait, where Windows has it (#1570).
    if let Some(full) = super::asleep::registers(ctx, memory, id) {
        return Some(full);
    }
    if let Some(full) = memory.thread_registers(id) {
        return Some(full);
    }
    if crate::kernel::suspend::asked(id) {
        return wait_stopped(ctx, memory, id);
    }
    if !memory.others_running() {
        return None;
    }
    crate::kernel::suspend::suspend(id)?;
    ask_to_stop(ctx, memory, id);
    let full = wait_stopped(ctx, memory, id);
    let_go(ctx, id);
    full
}

/// Thread `id`, asked to stop and read in a call on a CPU of its own
/// (the bare-metal kernel reads a thread in its call at once), once it
/// has stopped in its wait (#1570), within [`STOP_WAIT`].
fn wait_parked(id: u32) -> Option<crate::kernel::suspend::Parked> {
    let began = std::time::Instant::now();
    while crate::kernel::suspend::asked(id) && began.elapsed() < STOP_WAIT {
        if let Some(parked) = crate::kernel::suspend::parked(id) {
            return Some(parked);
        }
        crate::kernel::lock::unlocked(|| crate::win32::kobj::park(std::time::Duration::from_millis(1)));
    }
    None
}

/// SetThreadContext on thread `id` (#642): `change` makes its registers
/// from those it stopped with, and it goes on from them once resumed. A
/// thread running its own code on a CPU of its own is stopped for it
/// and goes on at once, from them (Windows does the same through an APC;
/// where it was is unknown to the caller, as Windows documents). A thread
/// in a wait (stopped there, or off the CPU in it taking turns) finishes
/// the wait first, then goes on from them (#1570, `asleep`). False when
/// the thread is in another call, where the registers it would go on
/// from are the call's to give. Not the running thread.
pub fn set_stopped_registers(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, change: impl FnOnce(&mut crate::kernel::memory::FullRegisters)) -> bool {
    // Created suspended and not run yet: it starts from them (#2348).
    if super::unstarted::is(ctx, id) {
        return super::unstarted::set(ctx, memory, id, change);
    }
    let temporary = !crate::kernel::suspend::asked(id) && memory.others_running();
    if temporary {
        if crate::kernel::suspend::suspend(id).is_none() {
            return false;
        }
        ask_to_stop(ctx, memory, id);
    }
    let read = wait_stopped(ctx, memory, id).is_some();
    // (In a call on a CPU of its own, read at once: it parks itself as it
    // sees its suspension, unless it is asleep in a wait, set here, #1603.)
    let in_call = read && memory.others_running() && !super::asleep::in_wait(ctx, id);
    let set = match crate::kernel::suspend::parked(id).or_else(|| in_call.then(|| wait_parked(id)).flatten()) {
        Some(parked) => {
            let mut registers = parked.registers;
            change(&mut registers);
            crate::kernel::suspend::set_parked(id, registers)
        }
        None => super::asleep::set_off_cpu(ctx, memory, id, change).unwrap_or(false),
    };
    if temporary {
        let_go(ctx, id);
    }
    set
}

/// Note the exit codes of started programs that have ended.
pub(super) fn refresh_processes(ctx: &ApiContext) {
    let Some(launcher) = ctx.shared.try_borrow().ok().map(|s| s.launcher.0.clone()) else { return };
    // (A caller further up may be looking at the state: the next look
    // catches up.)
    let Ok(mut shared) = ctx.shared.try_borrow_mut() else { return };
    let mut ended = Vec::new();
    let sync = &mut shared.sync;
    let objects = &mut sync.objects;
    sync.processes.retain(|&handle| {
        // (Closed, or the handle made again as something else: forgotten.)
        let Some(Object::Process { pid, exit: exit @ None, .. }) = objects.get_mut(&handle) else { return false };
        *exit = launcher.as_ref().and_then(|l| l.exit_code(*pid)).or_else(|| crate::win32::kobj::exit_code(*pid));
        if exit.is_some() {
            ended.push(handle);
        }
        exit.is_none()
    });
    drop(shared);
    // The threads waiting for them (the thread that looked may be another).
    for handle in ended {
        wake_handle(ctx, handle);
    }
}
