//! A memory barrier across processors: Windows' `FlushProcessWriteBuffers`.
//!
//! A fence orders only the processor that runs it. Two threads that each
//! write one flag and then read the other's (Dekker's pattern) need both
//! to fence, or the store buffer lets each read the other's old value.
//! Programs that keep one side fast (no fence) make the other side run
//! `FlushProcessWriteBuffers`, which Windows does by interrupting every
//! processor running the process's threads and waiting until each has:
//! the interrupt drains that processor's store buffer, so what it wrote
//! before is visible after the call, and what it reads after the
//! interrupt is what the caller wrote before the call.
//!
//! .NET's CoreCLR depends on it to stop threads for a garbage collection:
//! a thread back from native code sets "in cooperative mode" and then
//! reads "a collection waits" without a fence; the collector sets "a
//! collection waits", calls `FlushProcessWriteBuffers`, then reads every
//! thread's mode. With the call doing nothing, a thread on another
//! processor could go on running managed code while the collector,
//! having read it as in preemptive mode, moved its objects (#468).
//!
//! On the bare-metal kernel the `System` does it with an interrupt to each
//! other processor (and waits for each to answer); with `std` (the Linux
//! runner, where one guest thread runs at a time) a fence is all it takes.

use core::sync::atomic::{AtomicU64, Ordering};

/// How many barriers were asked for (what tests look at).
static COUNT: AtomicU64 = AtomicU64::new(0);

/// Every processor that may run this process's threads: fenced, with what
/// each wrote before made visible to the caller (see the module).
pub fn flush_process_write_buffers() {
    COUNT.fetch_add(1, Ordering::SeqCst);
    #[cfg(not(feature = "std"))]
    super::bare::system().flush_write_buffers();
    #[cfg(feature = "std")]
    core::sync::atomic::fence(Ordering::SeqCst);
}

/// How many barriers were asked for since start.
pub fn count() -> u64 {
    COUNT.load(Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_call_is_counted() {
        let before = count();
        flush_process_write_buffers();
        flush_process_write_buffers();
        assert!(count() >= before + 2);
    }
}
