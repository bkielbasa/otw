//! GetThreadContext and SetThreadContext of a thread asleep in a wait
//! (#1570), in this process or another: what debuggers, sampling
//! profilers, crash reporters and garbage collectors that suspend threads
//! (.NET, Go, Boehm, Mono) do to threads that are mostly waiting.
//!
//! Windows (scripts/windows-oracle/ctx1108.c round 1570, x64 and x86,
//! Server 2025 and 2022, notes/ctx1108.md):
//!
//! - suspended in a wait, a thread's PC is in NTDLL's system call stub
//!   of the wait (NtWaitForSingleObject, NtWaitForMultipleObjects,
//!   NtDelayExecution, NtReadFile; GetMessage's is win32u's
//!   NtUserGetMessage), just past its `syscall` (x86's `call edx`); its
//!   stack pointer points at the return address into the caller; x64's
//!   Rax is the service number, x86's Eax 0;
//! - SetThreadContext of it succeeds; a new PC is not run at once: the
//!   thread finishes its wait first (the object it waited for is taken:
//!   an auto-reset event is reset; signalled while the thread is still
//!   suspended, it is taken as the thread is resumed), then runs there,
//!   Rax (Eax) the wait's status (0 signalled, 0xC0 for an alertable wait
//!   ended by an APC), Rcx an address of no module (0 after an APC), Rdx 0, the stack
//!   pointer and the other registers as set (CONTEXT_INTEGER's Rbx);
//!   Sleep(INFINITE) never gets there;
//! - a context set back unchanged, or with only Rax changed, has the
//!   wait return as it would: its result, not the Rax set;
//! - a thread of the same process answers the same.
//!
//! OTW keeps a waiting thread's registers where it stopped (a thread on a
//! CPU of its own as its runner parks it in the wait, `park_in_call`;
//! one taking turns off the CPU in its wait), in that shape
//! ([`shape`]); registers set are kept (`kernel::suspend`) until the
//! wait ends ([`wait_ended`]) and taken up as its call returns
//! ([`land`]). A thread asleep in its wait on a CPU of its own, not
//! (yet) stopped, is read and set in the same shape where its runner
//! reads a thread in its call ([`sleeps`]: the bare-metal kernel's), as
//! Windows answers without SuspendThread first (round 1603, #1603).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::Wait;
use crate::kernel::memory::FullRegisters;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

/// The NTDLL function Windows waits in for `wait`: one handle
/// NtWaitForSingleObject, more NtWaitForMultipleObjects, none
/// NtDelayExecution (Sleep, SleepEx); the waits OTW makes for critical
/// sections, slim locks and addresses are given NtWaitForSingleObject
/// (all in NTDLL, as every wait measured). None for a wait that takes
/// messages: Windows' is win32u's, which OTW has not.
fn wait_function(wait: &Wait) -> Option<&'static str> {
    if wait.messages {
        return None;
    }
    let other = wait.section != 0 || wait.srw != 0 || wait.wake_key != 0 || wait.address != 0;
    Some(match wait.handles.len() {
        0 if !other => "NtDelayExecution",
        0 | 1 => "NtWaitForSingleObject",
        _ => "NtWaitForMultipleObjects",
    })
}

/// `full`, the registers of a thread in a wait where its call returns,
/// as Windows gives them: the PC past the `syscall` of the wait's stub
/// in NTDLL, the stack pointer at the return address, x64's Rax the
/// service number and x86's Eax 0 (`ctx1108.c` round 1570, "kind ...").
/// Unchanged for a wait OTW has no stub for (messages, ARM64).
pub fn shape(ctx: &ApiContext, wait: &Wait, full: &mut FullRegisters) {
    shape_in(ctx, wait_function(wait), full);
}

/// [`shape`] for a wait in NTDLL's `function` (None: unchanged).
fn shape_in(ctx: &ApiContext, function: Option<&str>, full: &mut FullRegisters) {
    let Some((pc, service)) = function.and_then(|name| crate::win32::nt::service_stub_return(ctx, name)) else { return };
    let x64 = ctx.shared.borrow().x64;
    full.rip = u64::from(pc);
    full.gpr[4] = full.gpr[4].wrapping_sub(if x64 { 8 } else { 4 });
    full.gpr[0] = if x64 { u64::from(service) } else { 0 };
}

/// The waiting thread, asked to stop, has been parked by its runner
/// (`park_in_call`), or is parked here from its registers at the call
/// where the runner does not (the bare-metal kernel's): its registers in
/// Windows' shape (once). (Taking turns, it comes off the CPU, where
/// [`registers`] reads it.)
pub(super) fn note_parked(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, wait: &Wait) {
    if crate::kernel::suspend::parked(thread).is_none() && memory.others_running() {
        let (x64, arm64) = (memory.ptr_size() == 8, memory.is_arm64());
        let Some(mut full) = crate::win32::nt6::current_registers(memory, x64, arm64) else { return };
        crate::kernel::memory::at_call_return(&mut full, x64 || arm64, arm64, &mut |at| u32::try_from(at).ok().and_then(|at| memory.read_ptr(at)));
        crate::kernel::suspend::park(thread, full, true);
    }
    crate::kernel::suspend::reshape(thread, |full| shape(ctx, wait, full));
}

/// The calling thread, on a CPU of its own, is about to sleep in `wait`
/// without its process's lock: until it [`woke`], a thread reading or
/// setting its registers meanwhile (GetThreadContext without
/// SuspendThread first, or before it has seen its suspension, #1603)
/// finds it in Windows' shape for the wait, as its runner reads it in
/// its call (the bare-metal kernel's: its registers at the call), not
/// where the call returns.
pub(super) fn sleeps(ctx: &ApiContext, thread: u32, wait: &Wait) {
    ctx.shared.borrow_mut().sync.sleeping.insert(thread, wait_function(wait));
}

/// The calling thread has taken its process's lock back from its sleep
/// in a wait ([`sleeps`]).
pub(super) fn woke(ctx: &ApiContext, thread: u32) {
    ctx.shared.borrow_mut().sync.sleeping.remove(&thread);
}

/// Whether thread `id` is in a wait whose registers are read and set
/// here (off the CPU in it taking turns, or asleep in it on a CPU of its
/// own): SetThreadContext parks it from those (`set_off_cpu`) rather
/// than waiting for it to park itself.
pub(super) fn in_wait(ctx: &ApiContext, id: u32) -> bool {
    let shared = ctx.shared.borrow();
    shared.sync.waits.contains_key(&id) || shared.sync.sleeping.contains_key(&id)
}

/// Thread `id`'s registers while it waits: those kept while it is
/// stopped in its wait (parked, maybe changed since), or, off the CPU in
/// its wait taking turns or asleep in it on a CPU of its own
/// ([`sleeps`]), as its runner reads them, in Windows' shape.
pub(super) fn registers(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32) -> Option<FullRegisters> {
    if let Some(parked) = crate::kernel::suspend::parked(id).filter(|p| p.in_call) {
        return Some(parked.registers);
    }
    let function = {
        let shared = ctx.shared.borrow();
        match shared.sync.waits.get(&id) {
            Some(wait) => wait_function(wait),
            None => *shared.sync.sleeping.get(&id)?,
        }
    };
    let mut full = memory.thread_registers(id)?;
    shape_in(ctx, function, &mut full);
    Some(full)
}

/// SetThreadContext of thread `id`, off the CPU in its wait taking
/// turns: its registers are kept, changed by `change`, for the wait's
/// end. None when it is not in a wait (the change is not made).
pub(super) fn set_off_cpu(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, change: impl FnOnce(&mut FullRegisters)) -> Option<bool> {
    if crate::kernel::suspend::parked(id).is_some() {
        return None;
    }
    let full = registers(ctx, memory, id)?;
    crate::kernel::suspend::park(id, full.clone(), true);
    crate::kernel::suspend::reshape(id, |_| {});
    let mut changed = full;
    change(&mut changed);
    Some(crate::kernel::suspend::set_parked(id, changed))
}

/// The calling thread's wait has ended (not come off the CPU to be made
/// again): registers set while it waited are due as its call returns.
pub(super) fn wait_ended(memory: &dyn GuestMemory, thread: u32) {
    if crate::kernel::suspend::any_parked() {
        crate::kernel::suspend::call_ends(thread, || memory.callback_levels().len());
    }
}

/// An alertable wait's status when APCs ended it (WAIT_IO_COMPLETION).
const STATUS_USER_APC: u64 = 0xC0;

/// The registers a thread moved while it waited goes on from as its
/// wait's call returns with `result`: those set, Rax (Eax, X0) the
/// result, Rcx (Ecx) the new PC and Rdx (Edx) 0, as Windows'
/// return from the system call leaves them ("set integer: ... rax 0 rcx
/// other ... rdx 0"). None when the PC and stack pointer are as reported
/// (the context set back unchanged, or only Rax changed): the call
/// returns as it would, with its result ("set unchanged", "set rax-only":
/// exit 100).
pub fn landing(set: &FullRegisters, reported: &FullRegisters, result: u64, x64: bool, arm64: bool) -> Option<FullRegisters> {
    let mut full = set.clone();
    if arm64 {
        if set.arm64_pc == reported.arm64_pc && set.arm64_sp == reported.arm64_sp {
            return None;
        }
        full.arm64_x[0] = result;
        return Some(full);
    }
    if set.rip == reported.rip && set.gpr[4] == reported.gpr[4] {
        return None;
    }
    full.gpr[0] = if x64 { result } else { result & 0xFFFF_FFFF };
    // (An alertable wait its APCs ended comes back through their
    // dispatcher, with Rcx 0: "set alert: ... rax 0xc0 rcx 0".)
    full.gpr[1] = if result == STATUS_USER_APC { 0 } else { set.rip };
    full.gpr[2] = 0;
    Some(full)
}

/// As a call returns (`SystemCalls::call`): the calling thread goes on
/// from the registers SetThreadContext moved it to while it waited in
/// this call, if it did ([`landing`]).
pub fn land(ctx: &ApiContext, memory: &mut dyn GuestMemory, outcome: &ApiOutcome) {
    if !crate::kernel::suspend::any_parked() {
        return;
    }
    let thread = memory.current_thread();
    let Some((set, reported)) = crate::kernel::suspend::take_landing(thread, || memory.callback_levels().len()) else { return };
    let (x64, arm64) = {
        let shared = ctx.shared.borrow();
        (shared.x64, shared.arm64)
    };
    let result = outcome.wide.unwrap_or(u64::from(outcome.value));
    let Some(full) = landing(&set, &reported, result, x64, arm64) else { return };
    if x64 || arm64 {
        memory.request_resume_full(full);
        return;
    }
    // (A 32-bit thread's registers, as NtContinue gives them.)
    let r = |slot: usize| full.gpr[slot] as u32;
    memory.request_resume(crate::kernel::memory::Resume {
        eip: full.rip as u32,
        esp: r(4),
        ebp: r(5),
        regs: Some([r(0), r(3), r(1), r(2), r(6), r(7)]),
        eflags: Some(full.eflags as u32),
    });
}
