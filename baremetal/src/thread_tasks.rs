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

/// How many processors the program is told it has (GetSystemInfo and
/// the rest, `SharedState::processors`): with tasks of their own
/// (`own_tasks`), its threads run on all `cpus` at once; taking turns, on
/// one. Telling it one while they ran on several broke .NET's GC: CoreCLR
/// on one processor allocates for every thread from one context, guarded
/// without a locked instruction (#468).
pub fn processors(own_tasks: bool, cpus: usize) -> u32 {
    if own_tasks {
        cpus.clamp(1, 64) as u32
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_told_of_the_processors_its_threads_run_on() {
        // Threads with tasks of their own run on every CPU at once: a
        // program must not take itself for alone on one (CoreCLR then
        // allocates without locked instructions, #468).
        assert_eq!(processors(own_tasks(true, 8, None), 8), 8);
        assert_eq!(processors(own_tasks(false, 2, None), 2), 2);
        // Taking turns on one task: one, as before.
        assert_eq!(processors(own_tasks(true, 8, Some("0")), 8), 1);
        assert_eq!(processors(own_tasks(true, 1, None), 1), 1);
        // One processor group at most.
        assert_eq!(processors(true, 256), 64);
    }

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
