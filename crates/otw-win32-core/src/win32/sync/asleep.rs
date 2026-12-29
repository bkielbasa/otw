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
//! A wait for messages is in win32u's stub of its USER32 call
//! (`nt::win32u`), USER32's return address at its stack pointer where
//! Windows has one there ([`frame`]); a blocking read's naps in NtReadFile's
//! ([`reads`]; round 1602, #1602). (ARM64: not measured, left as it was.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::Wait;
use crate::kernel::memory::{FullRegisters, GuestMemoryAt};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

/// The system call stub Windows has a waiting thread in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stub {
    /// NTDLL's stub of the function.
    Ntdll(&'static str),
    /// win32u's stub of the function (a wait for messages, #1602).
    Win32u(&'static str),
}

/// The win32u functions Windows waits for messages in (`ctx1108.c` round
/// 1602): GetMessage's, ...
pub const GET_MESSAGE: &str = "NtUserGetMessage";
/// ... MsgWaitForMultipleObjects' and MsgWaitForMultipleObjectsEx's, ...
pub const MSG_WAIT: &str = "NtUserMsgWaitForMultipleObjectsEx";
/// ... and WaitMessage's.
pub const WAIT_MESSAGE: &str = "NtUserWaitMessage";

/// Whether Windows' USER32 calls win32u's `function` itself, so that a
/// thread waiting in it has USER32's return address at its stack pointer
/// (round 1602, Server 2025: "[sp] USER32"): GetMessage's; MsgWait's of a
/// 32-bit process (a 64-bit one's USER32 jumps to it: "[sp] image");
/// never WaitMessage's.
fn through_user32(function: &str, x64: bool) -> bool {
    function == GET_MESSAGE || (function == MSG_WAIT && !x64)
}

/// The stub Windows waits in for `wait` of `thread`: one handle
/// NtWaitForSingleObject, more NtWaitForMultipleObjects, none
/// NtDelayExecution (Sleep, SleepEx), or NtReadFile while the thread is
/// in a blocking read ([`reads`]: its naps); the waits OTW makes for
/// critical sections, slim locks and addresses are given
/// NtWaitForSingleObject (all in NTDLL, as every wait measured); a wait
/// for messages win32u's function of its call. None for a wait for
/// messages OTW does not know the call of.
fn stub_of(ctx: &ApiContext, thread: Option<u32>, wait: &Wait) -> Option<Stub> {
    if wait.messages {
        return wait.win32u.map(Stub::Win32u);
    }
    let other = wait.section != 0 || wait.srw != 0 || wait.wake_key != 0 || wait.address != 0;
    Some(Stub::Ntdll(match wait.handles.len() {
        0 if !other => thread.and_then(|t| ctx.shared.borrow().sync.reads.get(&t).copied()).unwrap_or("NtDelayExecution"),
        0 | 1 => "NtWaitForSingleObject",
        _ => "NtWaitForMultipleObjects",
    }))
}

/// The calling thread is in a blocking read (a pipe's ReadFile, a
/// console's): until [`read_over`], its naps are NtReadFile's wait, as
/// Windows has such a thread (round 1602: "read: pc ntdll NtReadFile",
/// "conread: pc ntdll NtReadFile").
pub fn reads(ctx: &ApiContext, thread: u32) {
    ctx.shared.borrow_mut().sync.reads.insert(thread, "NtReadFile");
}

/// The calling thread's blocking read is over.
pub fn read_over(ctx: &ApiContext, thread: u32) {
    ctx.shared.borrow_mut().sync.reads.remove(&thread);
}

/// `full`, the registers of a thread in a wait where its call returns,
/// as Windows gives them: the PC past the `syscall` of the wait's stub
/// in NTDLL, the stack pointer at the return address, x64's Rax the
/// service number and x86's Eax 0 (`ctx1108.c` round 1570, "kind ...").
/// Unchanged for a wait OTW has no stub for (ARM64).
pub fn shape(ctx: &ApiContext, wait: &Wait, full: &mut FullRegisters) {
    shape_in(ctx, stub_of(ctx, None, wait), full);
}

/// [`shape`] for a wait in `stub` (None: unchanged). In win32u's stub
/// of a function USER32 calls ([`through_user32`]), the stack pointer is
/// at USER32's return address ([`frame`]), the program's past it.
fn shape_in(ctx: &ApiContext, stub: Option<Stub>, full: &mut FullRegisters) {
    let x64 = ctx.shared.borrow().x64;
    let (found, user32) = match stub {
        Some(Stub::Ntdll(name)) => (crate::win32::nt::service_stub_return(ctx, name), false),
        Some(Stub::Win32u(name)) => (crate::win32::nt::win32u::win32u_stub_return(ctx, name), through_user32(name, x64)),
        None => return,
    };
    let Some((pc, service)) = found else { return };
    let size = if x64 { 8 } else { 4 };
    full.rip = u64::from(pc);
    full.gpr[4] = full.gpr[4].wrapping_sub(if user32 { 2 * size } else { size });
    full.gpr[0] = if x64 { u64::from(service) } else { 0 };
}

/// Where USER32's call of win32u's stub returns (`memory::USER32_RETURN`)
/// in this process.
pub fn user32_return(ctx: &ApiContext) -> Option<u32> {
    let user32 = crate::win32::kernel32::process_module_handle(ctx, "user32.dll")?;
    Some(user32 + crate::kernel::memory::USER32_RETURN)
}

/// The calling thread, at its call (its registers at the call's thunk,
/// the return address at its stack pointer), is about to wait in `wait`:
/// for a wait Windows has in a win32u stub USER32 calls, USER32's return
/// address goes under the program's, where [`shape`] has the stack
/// pointer, so that a stack walk from the context goes through USER32 to
/// the program, as on Windows ("[sp] USER32"; x64 "walk USER32 image").
/// (Below the stack pointer, which nothing of the thread's uses while it
/// is in the call; written again each time it waits, as a callback run
/// meanwhile may have used it.)
pub(super) fn frame(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, wait: &Wait) {
    let x64 = ctx.shared.borrow().x64;
    let Some(Stub::Win32u(function)) = stub_of(ctx, Some(thread), wait) else { return };
    if !through_user32(function, x64) || memory.is_arm64() {
        return;
    }
    let Some(back) = user32_return(ctx) else { return };
    let Some(at_call) = crate::win32::nt6::current_registers(memory, x64, false) else { return };
    let at = at_call.gpr[4].wrapping_sub(if x64 { 8 } else { 4 });
    let _ = memory.write_ptr_at(at, u64::from(back));
}

/// The waiting thread, asked to stop, has been parked by its runner
/// (`park_in_call`), or is parked here from its registers at the call
/// where the runner does not (the bare-metal kernel's): its registers in
/// Windows' shape (once). (Taking turns, it comes off the CPU, where
/// [`registers`] reads it.)
pub(super) fn note_parked(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, wait: &Wait) {
    frame(ctx, memory, thread, wait);
    if crate::kernel::suspend::parked(thread).is_none() && memory.others_running() {
        let (x64, arm64) = (memory.ptr_size() == 8, memory.is_arm64());
        let Some(mut full) = crate::win32::nt6::current_registers(memory, x64, arm64) else { return };
        crate::kernel::memory::at_call_return(&mut full, x64 || arm64, arm64, &mut |at| u32::try_from(at).ok().and_then(|at| memory.read_ptr(at)));
        crate::kernel::suspend::park(thread, full, true);
    }
    let stub = stub_of(ctx, Some(thread), wait);
    crate::kernel::suspend::reshape(thread, |full| shape_in(ctx, stub, full));
}

/// The calling thread, on a CPU of its own, is about to sleep in `wait`
/// without its process's lock: until it [`woke`], a thread reading or
/// setting its registers meanwhile (GetThreadContext without
/// SuspendThread first, or before it has seen its suspension, #1603)
/// finds it in Windows' shape for the wait, as its runner reads it in
/// its call (the bare-metal kernel's: its registers at the call), not
/// where the call returns.
pub(super) fn sleeps(ctx: &ApiContext, thread: u32, wait: &Wait) {
    let stub = stub_of(ctx, Some(thread), wait);
    ctx.shared.borrow_mut().sync.sleeping.insert(thread, stub);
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
    let stub = {
        let shared = ctx.shared.borrow();
        match shared.sync.waits.get(&id) {
            Some(wait) => stub_of(ctx, Some(id), wait),
            None => *shared.sync.sleeping.get(&id)?,
        }
    };
    let mut full = memory.thread_registers(id)?;
    shape_in(ctx, stub, &mut full);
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
/// this call, if it did ([`landing`]). (Not inlined: the register sets
/// would be on the kernel stack in every callback level, #2748.)
#[inline(never)]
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
