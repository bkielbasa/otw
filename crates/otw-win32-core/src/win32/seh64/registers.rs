//! A thread's registers, kept in boxes (#2748).
//!
//! A `FullRegisters` is 1.4 KiB. A dispatch and an unwind hold several, and
//! call the program's handlers meanwhile: on the bare-metal kernel each such
//! handler that faults is one more dispatch on the same kernel stack. So
//! they are held in boxes, and a register set is by value only in the
//! functions here, never inlined, which have returned before a handler is
//! called: the copy they make is no part of their caller's frame.

#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::reg_sp;
use crate::{kernel::memory::FullRegisters, win32::GuestMemory};

/// The running thread's registers (zeros where the memory has none).
#[inline(never)]
pub(super) fn current(memory: &mut dyn GuestMemory) -> Box<FullRegisters> {
    Box::new(memory.full_registers().unwrap_or_default())
}

/// The running thread's stack pointer.
#[inline(never)]
pub(super) fn stack_pointer(memory: &mut dyn GuestMemory) -> Option<u64> {
    let arm64 = memory.is_arm64();
    memory.full_registers().map(|regs| reg_sp(arm64, &regs))
}

/// Another copy of `regs`.
#[inline(never)]
pub(super) fn copy(regs: &FullRegisters) -> Box<FullRegisters> {
    Box::new(regs.clone())
}

/// The thread goes on at `regs`.
#[inline(never)]
pub(super) fn resume_at(memory: &mut dyn GuestMemory, regs: Box<FullRegisters>) {
    memory.request_resume_full(*regs);
}
