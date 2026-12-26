//! What the kernel needs of a subsystem to answer a call without the
//! process's lock (#2372).
//!
//! Every call a program makes takes its process's lock. Some need
//! nothing of the process: a clock, a byte swap, a look at a set of
//! sockets in the caller's own memory. The subsystem says which
//! ([`SystemCalls::lockless_code`](crate::syscall::SystemCalls), asked
//! with the lock, once an import) and hands the kernel an answerer
//! ([`Calls`]) that any thread may use with no lock held: it touches no
//! state of the process but what is atomic, and the program's memory
//! only through the [`Memory`] the kernel gives it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// An import not looked at yet.
pub const UNKNOWN: u8 = 0;
/// An import that always takes the lock.
pub const NOT_HANDLED: u8 = 0xFF;

/// The program's memory, as a call without the lock may use it: `None`
/// where it may not (the call then goes the usual way, with the lock).
/// The kernel that implements it keeps the memory from being freed
/// under the copy (the bare-metal kernel: `frame_readers`; the hosted
/// runner: `cpu::lockless`).
pub trait Memory {
    fn read(&mut self, va: u64, len: usize) -> Option<Vec<u8>>;
    fn write(&mut self, va: u64, bytes: &[u8]) -> Option<()>;
}

/// A call's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer {
    pub value: u64,
    /// A 64-bit value: a 32-bit program gets its high half in EDX.
    pub wide: bool,
}

/// The calls a subsystem answers without its process's lock, by the
/// codes its `lockless_code` gave.
pub trait Calls: Send + Sync {
    /// The call's name, for the counts of OTW_STATS.
    fn name(&self, code: u8) -> Option<&'static str>;

    /// How many arguments the call takes from a 64-bit (`x64`) or a
    /// 32-bit program (which gets them popped: stdcall). None: such a
    /// program's call goes the usual way.
    fn arg_count(&self, code: u8, x64: bool) -> Option<usize>;

    /// The call's answer, or None: nothing was done that the call made
    /// again with the lock does not do over.
    fn answer(&self, code: u8, x64: bool, args: &[u64], memory: &mut dyn Memory) -> Option<Answer>;
}
