//! How deep a program's thread may go into callbacks on the bare-metal
//! kernel (#2715).
//!
//! A call that calls the program back (a window procedure, an exception
//! handler) stays on the thread's kernel stack until the callback returns,
//! and the callback may make such calls itself. The kernel stack does not
//! grow, and nothing lies between it and the block of the heap below it. A
//! count of levels alone does not keep a thread on it: how much a level
//! takes depends on the call and on the compiler's frames (31 to 34 KiB for
//! an exception handler that faults, measured in December 2026), and a
//! program whose exception handlers fault again and again (PeaZip) got to
//! the end of the stack long before the count ended it, and wrote over the
//! kernel's heap. So the stack that is left is looked at too.

/// A task's kernel stack.
pub const STACK_SIZE: usize = 1 << 20;

/// Callbacks within callbacks, at most.
pub const MOST_LEVELS: usize = 48;

/// The kernel stack kept for the calls the innermost callback makes, which
/// call nothing back (up to 58 KiB seen).
pub const KEPT: u64 = 128 << 10;

/// The bytes at the low end of a kernel stack that say whether it was used
/// up ([`used_up`]).
pub const END: usize = 256;

/// Whether a thread `levels` callbacks deep may have one more: `stack` is
/// where its kernel stack ends and its stack pointer there (None: it runs
/// on none of its own, and the count decides). If not, the call that would
/// make the callback gets no answer.
pub fn one_more(levels: usize, stack: Option<(u64, u64)>) -> bool {
    levels < MOST_LEVELS && stack.is_none_or(|(low, sp)| sp.saturating_sub(low) > KEPT)
}

/// Whether a kernel stack (made of zeros) was used to its end: its thread
/// then very likely ran over it, into memory that is not its own.
pub fn used_up(stack: &[u8]) -> bool {
    stack.iter().take(END).any(|&byte| byte != 0)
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
        // An exception handler that faults: 48 of these are more than the
        // whole stack.
        let frame = 34 << 10;
        assert!(frame * MOST_LEVELS as u64 > STACK_SIZE as u64);
        let (levels, left) = deepest(frame);
        assert!((20..MOST_LEVELS).contains(&levels), "{levels}");
        assert!(left > KEPT - frame, "{left} bytes left");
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
        let mut stack = vec![0u8; 4096];
        stack[END] = 1;
        assert!(!used_up(&stack), "near its end");
        stack[END - 1] = 1;
        assert!(used_up(&stack));
    }
}
