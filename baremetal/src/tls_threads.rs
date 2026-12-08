//! Which threads a DLL loaded at run time gives its static TLS (#192).
//!
//! A DLL with a TLS directory (`__declspec(thread)` variables) that is
//! loaded with LoadLibrary after threads exist needs a block in every
//! thread's TLS array (`TEB.ThreadLocalStoragePointer`), as Windows Vista
//! and later give it. The runner keeps its threads in three places: the
//! threads running now (nested in each other's waits), those waiting their
//! turn, and, with threads on several CPUs, the worker tasks. Leaving out
//! the workers left Firefox's threads with no block for libGLESv2: ANGLE's
//! first `mov [tls+8], rax` faulted on a null array entry.

use alloc::vec::Vec;

/// Every thread's TEB, from each of the runner's lists, once each.
pub fn thread_blocks(
    running: impl IntoIterator<Item = u64>,
    waiting: impl IntoIterator<Item = u64>,
    workers: impl IntoIterator<Item = u64>,
) -> Vec<u64> {
    let mut blocks: Vec<u64> = running.into_iter().chain(waiting).chain(workers).filter(|&teb| teb != 0).collect();
    blocks.sort_unstable();
    blocks.dedup();
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_threads_get_the_block_too() {
        // The first thread runs, one thread waits its turn, two run as
        // tasks on other CPUs: all four.
        let blocks = thread_blocks([0x7FFD_E000], [0x7FFD_C000], [0x7FFD_A000, 0x7FFD_8000]);
        assert_eq!(blocks, [0x7FFD_8000, 0x7FFD_A000, 0x7FFD_C000, 0x7FFD_E000]);
    }

    #[test]
    fn a_thread_in_two_lists_grows_once() {
        // A worker running now is in the running list as well: its array
        // must grow once, or the second copy would lose the first's block.
        let blocks = thread_blocks([0x7FFD_E000, 0x7FFD_A000], [], [0x7FFD_A000, 0]);
        assert_eq!(blocks, [0x7FFD_A000, 0x7FFD_E000]);
    }
}
