//! How deep a program's thread may go into callbacks on the bare-metal
//! kernel (#2715).
//!
//! A call that calls the program back (a window procedure, an exception
//! handler) stays on the thread's kernel stack until the callback returns,
//! and the callback may make such calls itself. The kernel stack does not
//! grow, and nothing lies between it and the block of the heap below it. A
//! count of levels alone does not keep a thread on it: how much a level
//! takes depends on the call and on the compiler's frames, and a program
//! whose exception handlers fault again and again (PeaZip) got to the end of
//! the stack long before the count ended it, and wrote over the kernel's
//! heap. So the stack that is left is looked at too.
//!
//! What a level takes in the x86_64 kernel, by `scripts/kernel-frames.py`
//! (December 2026): an exception handler that faults 5.5 KiB (32 before its
//! frames kept their registers in boxes, #2748), a window procedure called
//! by SendMessage 6, one called by the deepest ways through CreateWindow 14.

use core::mem::MaybeUninit;

#[allow(unused_imports)]
use crate::platform::prelude::*;

/// The bytes of a task's kernel stack: [`MOST_LEVELS`] of 8 KiB over
/// [`KEPT`]. All of it is the machine's memory from the start (a fault on
/// a kernel stack could not make a page of it), for every thread.
pub const STACK_SIZE: usize = 512 << 10;

/// Callbacks within callbacks, at most.
pub const MOST_LEVELS: usize = 48;

/// The kernel stack kept for the calls the innermost callback makes, which
/// call nothing back (up to 58 KiB seen).
pub const KEPT: u64 = 128 << 10;

/// The bytes at the low end of a kernel stack that say whether it was used
/// up ([`Stack::used_up`]).
pub const END: usize = 256;

/// What a stack is made of: its ends are 16-byte aligned, as both CPUs
/// want a stack pointer.
type Unit = MaybeUninit<u128>;
const UNIT: usize = core::mem::size_of::<Unit>();

/// A task's kernel stack.
///
/// Of a new one only the end is written (#2748). Zeroing the whole of it
/// cost every thread a write to memory most threads never use, and the
/// CPU's caches.
pub struct Stack(Box<[Unit]>);

impl Stack {
    /// A stack of [`STACK_SIZE`] bytes; `cleared`: all zeros, so that
    /// [`Self::used`] can tell how far it was used.
    pub fn new(cleared: bool) -> Self {
        let mut units = Box::new_uninit_slice(STACK_SIZE / UNIT);
        let clear = if cleared { units.len() } else { END / UNIT };
        units[..clear].fill(MaybeUninit::zeroed());
        Self(units)
    }

    /// Where it ends: the lowest address of it.
    pub fn low(&self) -> u64 {
        self.0.as_ptr() as u64
    }

    /// Where it begins: the address after its last byte.
    pub fn high(&self) -> u64 {
        self.low() + STACK_SIZE as u64
    }

    /// Whether it was used to its end: its thread then very likely ran
    /// over it, into memory that is not its own.
    pub fn used_up(&self) -> bool {
        self.first_used(END).is_some()
    }

    /// The bytes used of a stack made `cleared`.
    pub fn used(&self) -> usize {
        self.first_used(STACK_SIZE).map_or(0, |at| STACK_SIZE - at)
    }

    /// Where the first word that is not zero is, in the lowest `bytes`.
    fn first_used(&self, bytes: usize) -> Option<usize> {
        let words = self.0.as_ptr() as *const u64;
        // SAFETY: in the stack, and written when it was made. (Volatile: a
        // task's code writes there, the compiler not knowing.)
        (0..bytes / 8).find(|&at| unsafe { words.add(at).read_volatile() } != 0).map(|at| at * 8)
    }
}

/// Whether a thread `levels` callbacks deep may have one more: `stack` is
/// where its kernel stack ends and its stack pointer there (None: it runs
/// on none of its own, and the count decides). If not, the call that would
/// make the callback gets no answer.
pub fn one_more(levels: usize, stack: Option<(u64, u64)>) -> bool {
    levels < MOST_LEVELS && stack.is_none_or(|(low, sp)| sp.saturating_sub(low) > KEPT)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How deep a thread gets whose every level takes `frame` bytes of its
    /// stack, and what is left of the stack there.
    fn deepest(frame: u64) -> (usize, u64) {
        let (low, mut levels) = (0x10_0000, 0);
        let mut sp = low + STACK_SIZE as u64;
        while one_more(levels, Some((low, sp))) {
            sp -= frame;
            levels += 1;
        }
        (levels, sp - low)
    }

    #[test]
    fn small_levels_end_at_the_count() {
        assert_eq!(deepest(8 << 10).0, MOST_LEVELS);
    }

    #[test]
    fn large_levels_end_while_there_is_stack_for_a_call() {
        // As a window procedure below CreateWindow, and as an exception
        // handler that faulted took before #2748: 48 of these are more
        // than the stack has.
        for (frame, least) in [(15 << 10, 25), (34 << 10, 11)] {
            assert!(frame * MOST_LEVELS as u64 > STACK_SIZE as u64);
            let (levels, left) = deepest(frame);
            assert!((least..MOST_LEVELS).contains(&levels), "{levels}");
            assert!(left > KEPT - frame, "{left} bytes left");
        }
    }

    #[test]
    fn a_stack_pointer_past_the_end_makes_no_callback() {
        assert!(!one_more(0, Some((0x10_0000, 0xF_F000))));
    }

    #[test]
    fn without_a_stack_of_its_own_the_count_decides() {
        assert!(one_more(MOST_LEVELS - 1, None));
        assert!(!one_more(MOST_LEVELS, None));
    }

    #[test]
    fn a_stack_used_to_its_end_is_told_from_one_that_was_not() {
        let stack = Stack::new(false);
        let write = |at: usize| unsafe { ((stack.low() + at as u64) as *mut u8).write_volatile(1) };
        write(END);
        assert!(!stack.used_up(), "near its end");
        write(END - 1);
        assert!(stack.used_up());
    }

    #[test]
    fn a_cleared_stack_says_how_far_it_was_used() {
        let stack = Stack::new(true);
        assert_eq!((stack.low() % 16, stack.high() - stack.low()), (0, STACK_SIZE as u64));
        assert_eq!((stack.used(), stack.used_up()), (0, false));
        unsafe { ((stack.high() - 5000) as *mut u8).write_volatile(1) };
        assert_eq!((stack.used(), stack.used_up()), (5000, false));
    }
}
