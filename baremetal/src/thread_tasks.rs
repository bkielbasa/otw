//! Whether a process's threads get kernel tasks of their own (#373).
//!
//! A thread with a task of its own runs on whichever CPU is free, at the
//! same time as the process's other threads, and waits without holding
//! them up. Without one, the process's threads take turns on its first
//! thread's task: one runs the others from inside its waits, so they never
//! run on two CPUs at once, and a thread that spins (on a flag another
//! thread sets, without a system call) stalls them all.
//!
//! Every process's threads get tasks, 32-bit ones too: what a thread needs
//! of its own is per task already (its thread block through FS for 32-bit
//! code, GS for 64-bit, its callback levels, exception resume and signals),
//! and the subsystem's waits, critical sections and interlocked calls work
//! with threads on other CPUs. It was 64-bit only because the first such
//! runner (Unicorn on Linux) translated only 64-bit locked instructions as
//! host atomics. One CPU, or `OTW_PARALLEL_THREADS=0`: the threads take
//! turns.

/// `cpus`: how many the machine has; `setting`: `OTW_PARALLEL_THREADS`.
/// The program's bitness (`_x64`) does not matter.
pub fn own_tasks(_x64: bool, cpus: usize, setting: Option<&str>) -> bool {
    cpus > 1 && setting.is_none_or(|v| v != "0")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_32_bit_process_s_threads_get_tasks_of_their_own_as_64_bit_ones_do() {
        for x64 in [false, true] {
            assert!(own_tasks(x64, 4, None), "x64: {x64}");
            assert!(own_tasks(x64, 2, Some("1")), "x64: {x64}");
        }
    }

    #[test]
    fn on_one_cpu_or_when_switched_off_the_threads_take_turns() {
        for x64 in [false, true] {
            assert!(!own_tasks(x64, 1, None));
            assert!(!own_tasks(x64, 8, Some("0")));
        }
    }
}
