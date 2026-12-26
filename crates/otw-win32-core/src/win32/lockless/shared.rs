//! What the hosted runner answers without a process's lock (#2372): the
//! subsystem's side of `kernel::lockless::Calls`, handed to the kernel
//! once (`SystemCalls::lockless_calls`) and used from then on by any of
//! the process's threads with no lock held.
//!
//! It holds nothing of the process but the count of threads waiting for
//! a wake-up on an address (atomic: `AddressWaiters`), and answers only
//! the calls that need no more: the clocks, the time conversion, the
//! calls of `pure`, and a wake-up no thread waits for. The rest of
//! `lockless::CALLS` (the C runtime's heap, the debug strings, the
//! conversion to UTF-16, the random bytes) is the bare-metal kernel's
//! alone: it keeps their state where its threads reach it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{name_of, pure, wake_by_address, AddressWaiters};
use crate::kernel::lockless::{Answer, Calls};

/// The program's memory as the kernel gives it (`kernel::lockless::
/// Memory`: safe to touch for as long as the call takes), for the calls
/// of `lockless`: all of it is the caller's to use, where it is there.
struct Program<'a>(&'a mut dyn crate::kernel::lockless::Memory);

impl super::Memory for Program<'_> {
    fn read(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.0.read(va, len)
    }

    fn write(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.0.write(va, bytes)
    }

    fn read_present(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.0.read(va, len)
    }

    fn write_present(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.0.write(va, bytes)
    }
}

/// Whether the hosted runner answers `name` without the lock.
fn hosted(name: &str) -> bool {
    pure::own(name)
        || matches!(
            name,
            "timeGetTime" | "GetTickCount" | "GetTickCount64" | "GetSystemTimeAsFileTime" | "GetSystemTimePreciseAsFileTime" | "GetSystemTime" | "SystemTimeToFileTime"
                | "WakeByAddressSingle" | "WakeByAddressAll"
        )
}

/// A process's answerer (see the module).
pub struct Shared {
    waiters: std::sync::Arc<AddressWaiters>,
}

impl Shared {
    /// For the process whose waits are counted in `waiters`
    /// (`SyncState::address_waiters`).
    pub fn new(waiters: std::sync::Arc<AddressWaiters>) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self { waiters })
    }
}

impl Calls for Shared {
    fn name(&self, code: u8) -> Option<&'static str> {
        name_of(code)
    }

    fn arg_count(&self, code: u8, x64: bool) -> Option<usize> {
        let name = name_of(code).filter(|name| hosted(name))?;
        if x64 { Some(super::arg_count(name)) } else { pure::args32(name) }
    }

    fn answer(&self, code: u8, x64: bool, args: &[u64], memory: &mut dyn crate::kernel::lockless::Memory) -> Option<Answer> {
        let name = name_of(code).filter(|name| hosted(name))?;
        if name.starts_with("WakeByAddress") {
            // Only a 64-bit program's (`pure::args32`), and only when no
            // thread waits on the address: `wake_by_address` says why no
            // wake-up is missed.
            return wake_by_address(name, args, &self.waiters).filter(|_| x64).map(|value| Answer { value, wide: false });
        }
        pure::answer(name, x64, args, &mut Program(memory))
    }
}

#[cfg(test)]
#[path = "shared_tests.rs"]
mod tests;
