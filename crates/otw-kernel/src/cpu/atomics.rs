//! Locked instructions as host atomics, in every engine of the runner.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// Every engine translates locked instructions (`lock cmpxchg`, `lock
/// xadd`, `lock inc`, `xchg` with memory) as host atomics from now on,
/// whether a program's threads take turns or not. Called before a
/// process's first engine is made.
///
/// Threads that take turns on one engine need none, but a process is not
/// alone: each process runs on a host thread of its own, and a section
/// two of them map is the same host memory. Unicorn's plain translation
/// of a locked instruction is a load and a store, so two processes'
/// compare-and-swaps on a word of shared memory both succeeded. Chromium
/// keeps its IPC messages in shared memory handed out by a lock-free
/// allocator (compare-and-swap on words in the section): two processes
/// got the same block now and then, one's message overwrote the other's,
/// and the receiver refused it (VS Code's GPU process: Mojo
/// `VALIDATION_ERROR_ILLEGAL_MEMORY_RANGE`, then a window that never
/// answered again, #2418).
pub(crate) fn host_atomics() {
    static ON: std::sync::Once = std::sync::Once::new();
    ON.call_once(|| {
        unsafe extern "C" {
            fn otw_set_parallel_cpus(parallel: i32);
        }
        // SAFETY: a plain flag Unicorn reads when it looks a block up,
        // set before this process's first block is translated.
        unsafe { otw_set_parallel_cpus(1) };
    });
}
