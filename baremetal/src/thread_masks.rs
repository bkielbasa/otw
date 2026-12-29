//! Which CPUs a program's threads may run on (#2588): the masks
//! `SetProcessAffinityMask` and `SetThreadAffinityMask` leave the
//! scheduler, by system-wide thread id. A thread with no mask, and the
//! kernel's own tasks (thread 0), run on every CPU.

use alloc::collections::VecDeque;
use alloc::vec::Vec;

/// The masks of the threads that have one: few, so a list.
pub struct Masks(Vec<(u32, u64)>);

impl Masks {
    pub const fn new() -> Self {
        Masks(Vec::new())
    }

    /// Thread `thread` runs on the CPUs of `mask` (0: on any); how many
    /// threads have a mask now.
    pub fn set(&mut self, thread: u32, mask: u64) -> usize {
        self.0.retain(|&(id, _)| id != thread);
        if mask != 0 && thread != 0 {
            self.0.push((thread, mask));
        }
        self.0.len()
    }

    /// Whether `thread` may run on CPU `cpu`.
    pub fn allow(&self, thread: u32, cpu: usize) -> bool {
        match self.0.iter().find(|&&(id, _)| id == thread) {
            Some(&(_, mask)) => cpu < 64 && mask >> cpu & 1 != 0,
            None => true,
        }
    }
}

/// Take the first of `queue` that may run here; the others keep their
/// places.
pub fn take_first<T>(queue: &mut VecDeque<T>, may_run: impl Fn(&T) -> bool) -> Option<T> {
    let index = queue.iter().position(may_run)?;
    queue.remove(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_runs_on_the_cpus_of_its_mask() {
        let mut masks = Masks::new();
        let on = |masks: &Masks, thread| (0..70).filter(|&cpu| masks.allow(thread, cpu)).collect::<Vec<_>>();
        assert_eq!(masks.set(8, 0b1010), 1);
        assert_eq!(on(&masks, 8), [1, 3], "and on none past the 64 a mask names");
        assert_eq!(on(&masks, 12).len(), 70, "another thread on all");
        assert_eq!(masks.set(8, 1), 1, "in its old one's place");
        assert_eq!(on(&masks, 8), [0]);
        assert_eq!(masks.set(8, 0), 0);
        assert_eq!(on(&masks, 8).len(), 70);
        // The kernel's own tasks are kept nowhere.
        assert_eq!(masks.set(0, 1), 0);
    }

    #[test]
    fn a_cpu_takes_the_first_task_it_may_run_and_leaves_the_order() {
        let mut masks = Masks::new();
        masks.set(8, 0b01);
        masks.set(12, 0b10);
        let mut ready: VecDeque<u32> = [8, 12, 0, 16].into();
        let mut take = |cpu| take_first(&mut ready, |&thread| masks.allow(thread, cpu));
        assert_eq!([take(1), take(1), take(1), take(1)], [Some(12), Some(0), Some(16), None], "8 waits for CPU 0");
        assert_eq!(take(0), Some(8));
    }
}
