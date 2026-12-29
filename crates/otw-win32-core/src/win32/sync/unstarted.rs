//! A thread of the process's own created suspended, before it first runs
//! (#2348): the context GetThreadContext gives and SetThreadContext
//! changes, which the thread then starts from.
//!
//! Windows (scripts/windows-oracle/cont2348.c, section `suspended`, run
//! 52450967070, Server 2025 and 2022, x86 and x64): as another process's
//! first thread's (`remote_threads`, #1108) but for the start routine and
//! its parameter where that has the entry point and the PEB: in Rcx and
//! Rdx (x86 Eax and Ebx). SetThreadContext succeeds with any part: a new
//! start routine or parameter there is the one the thread starts with, and
//! a breakpoint set in the debug registers is hit once it runs.
//!
//! OTW's thread starts in `OTW_ThreadStart`, which has the DLLs told of it
//! first; its registers there are not the program's to change. (The
//! floating point state set reads back but is not what it starts with.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::remote_threads::{first_registers, FirstStart};
use crate::kernel::memory::FullRegisters;
use crate::win32::{ApiContext, GuestMemory};

/// A thread that has not run yet.
#[derive(Clone, Debug)]
pub(crate) struct Unstarted {
    routine: u32,
    parameter: u64,
    /// Its first context, once asked for.
    first: Option<FirstStart>,
}

/// What a thread starts with.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Start {
    Routine(u32, u64),
    /// SetThreadContext moved its program counter: from these registers.
    Registers(Box<FullRegisters>),
}

/// The running thread goes on from `full` (a changed program counter).
pub(super) fn go(memory: &mut dyn GuestMemory, full: FullRegisters) {
    if memory.ptr_size() == 8 {
        memory.request_resume_full(full);
        return;
    }
    let gpr = |index: usize| full.gpr[index] as u32;
    memory.request_resume(crate::win32::Resume {
        eip: full.rip as u32,
        esp: gpr(4),
        ebp: gpr(5),
        regs: Some([gpr(0), gpr(3), gpr(1), gpr(2), gpr(6), gpr(7)]),
        eflags: Some(full.eflags as u32),
    });
}

/// CreateThread made thread `id` suspended, to run `routine(parameter)`.
pub(super) fn note(ctx: &ApiContext, id: u32, routine: u32, parameter: u64) {
    ctx.shared.borrow_mut().sync.unstarted.insert(id, Unstarted { routine, parameter, first: None });
}

/// Whether thread `id` was created suspended and has not run yet.
pub(super) fn is(ctx: &ApiContext, id: u32) -> bool {
    ctx.shared.borrow().sync.unstarted.contains_key(&id)
}

/// Thread `id`'s first context, made when first asked for; None once it
/// runs (or was not created suspended).
fn first(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32) -> Option<FirstStart> {
    let Unstarted { routine, parameter, first } = ctx.shared.borrow().sync.unstarted.get(&id)?.clone();
    if first.is_some() {
        return first;
    }
    let teb = super::thread_facts(ctx, memory, id).0 as u32;
    let registers = first_registers(ctx, memory, teb, routine.into(), parameter);
    let first = FirstStart { thread: id, reported: registers.clone(), current: registers };
    if let Some(unstarted) = ctx.shared.borrow_mut().sync.unstarted.get_mut(&id) {
        unstarted.first = Some(first.clone());
    }
    Some(first)
}

/// Its registers, for GetThreadContext.
pub(super) fn registers(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32) -> Option<FullRegisters> {
    first(ctx, memory, id).map(|first| first.current)
}

/// SetThreadContext of it: `change` makes its registers from those it has.
/// False when it is not such a thread (nothing changed).
pub(super) fn set(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, change: impl FnOnce(&mut FullRegisters)) -> bool {
    let Some(mut first) = first(ctx, memory, id) else { return false };
    change(&mut first.current);
    if let Some(unstarted) = ctx.shared.borrow_mut().sync.unstarted.get_mut(&id) {
        unstarted.first = Some(first);
    }
    true
}

/// Thread `id` starts, made to run `routine(parameter)`: what it runs, its
/// context changed meanwhile or not.
pub(super) fn start(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, routine: u32, parameter: u64) -> Start {
    let unstarted = ctx.shared.borrow_mut().sync.unstarted.remove(&id);
    let Some(FirstStart { reported, current, .. }) = unstarted.and_then(|unstarted| unstarted.first) else {
        return Start::Routine(routine, parameter);
    };
    let (x64, arm64) = (memory.ptr_size() == 8, memory.is_arm64());
    let parts = |full: &FullRegisters| match (arm64, x64) {
        (true, _) => (full.arm64_pc, full.arm64_x[0], full.arm64_x[1]),
        (_, true) => (full.rip, full.gpr[1], full.gpr[2]),
        _ => (full.rip, full.gpr[0], full.gpr[3]),
    };
    let ((was_pc, was_routine, was_parameter), (pc, new_routine, new_parameter)) = (parts(&reported), parts(&current));
    if pc != was_pc {
        // (The stack pointer it has, unless that was changed too.)
        let mut full = memory.full_registers().unwrap_or_default();
        let (sp, arm64_sp) = (full.gpr[4], full.arm64_sp);
        (full.rip, full.gpr, full.eflags) = (current.rip, current.gpr, current.eflags);
        (full.arm64_pc, full.arm64_x, full.arm64_sp) = (current.arm64_pc, current.arm64_x, current.arm64_sp);
        if current.gpr[4] == reported.gpr[4] {
            full.gpr[4] = sp;
        }
        if current.arm64_sp == reported.arm64_sp {
            full.arm64_sp = arm64_sp;
        }
        return Start::Registers(Box::new(full));
    }
    let routine = if new_routine == was_routine { routine } else { crate::win32::x64::code(ctx, memory, new_routine) };
    Start::Routine(routine, if new_parameter == was_parameter { parameter } else { new_parameter })
}

#[cfg(test)]
#[path = "unstarted_tests.rs"]
mod tests;
