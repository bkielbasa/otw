//! KERNEL32's processor topology, error mode, DLL directories, thread
//! times and fibres as the MinGW and Rust runtimes (Git, rustup) and
//! Python ask at start-up. OTW's machine is the one GetSystemInfo
//! describes: one processor in one NUMA node, no large pages.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetLargePageMinimum" | "IsThreadAFiber" | "GetErrorMode" => 0,
        "GetNumaHighestNodeNumber" | "GetActiveProcessorCount" | "GetMaximumProcessorCount"
        | "GetActiveProcessorGroupCount" | "RemoveDllDirectory" | "AddDllDirectory" | "NeedCurrentDirectoryForExePathW"
        | "NeedCurrentDirectoryForExePathA" => 1,
        "GetNumaNodeProcessorMask" | "GetNumaProcessorNode" => 2,
        "IsProcessInJob" | "GetSystemTimeAdjustment" => 3,
        "GetThreadTimes" => 5,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    Some(match name {
        // The outs are whole here: a 64-bit program's may be above 4 GiB
        // (#1963).
        "GetNumaHighestNodeNumber" => {
            let _ = memory.write_u32_at(a[0], 0);
            1
        }
        "GetNumaNodeProcessorMask" => {
            // (node, &mask): node 0 has every processor (#468).
            if p(0) as u8 != 0 {
                return Some(0);
            }
            let _ = memory.write_u64_at(a[1], crate::win32::processor_mask(crate::win32::processor_count(ctx, memory.ptr_size() == 8)));
            1
        }
        // (processor, &node): node 0, for each processor there is.
        "GetNumaProcessorNode" => {
            let known = u32::from(p(0) as u8) < crate::win32::processor_count(ctx, memory.ptr_size() == 8);
            let _ = memory.write_bytes_at(a[1], &[if known { 0 } else { 0xFF }]);
            u64::from(known)
        }
        "GetLargePageMinimum" => 0,
        // (group): ALL_PROCESSOR_GROUPS (0xFFFF) or group 0, the one group:
        // the processors the program's threads run on (#468).
        "GetActiveProcessorCount" | "GetMaximumProcessorCount" => {
            if p(0) as u16 == 0 || p(0) as u16 == 0xFFFF {
                u64::from(crate::win32::processor_count(ctx, memory.ptr_size() == 8))
            } else {
                0
            }
        }
        "GetActiveProcessorGroupCount" => 1,
        // Threads are not fibres here (ConvertThreadToFiber makes none).
        "IsThreadAFiber" => 0,
        // What SetErrorMode last set.
        "GetErrorMode" => u64::from(ctx.shared.borrow().error_mode),
        // Directories added to the DLL search: a cookie, not yet searched.
        "AddDllDirectory" => {
            if p(0) == 0 {
                return Some(0);
            }
            let mut shared = ctx.shared.borrow_mut();
            shared.nt6.dll_directories += 1;
            shared.nt6.dll_directories as u64
        }
        "RemoveDllDirectory" => u64::from(p(0) != 0),
        // The current folder is searched for programs unless
        // NoDefaultCurrentDirectoryInExePath is set (it is not).
        "NeedCurrentDirectoryForExePathW" | "NeedCurrentDirectoryForExePathA" => 1,
        // (process, &result, ...): not in a job.
        "IsProcessInJob" => {
            let _ = memory.write_u32_at(a[2], 0);
            1
        }
        "GetSystemTimeAdjustment" => {
            // 15.625 ms ticks, no adjustment.
            let _ = memory.write_u32_at(a[0], 156_250);
            let _ = memory.write_u32_at(a[1], 156_250);
            let _ = memory.write_u32_at(a[2], 1);
            1
        }
        "GetThreadTimes" => {
            // (thread, &creation, &exit, &kernel, &user): created when the
            // process started; the time it ran is not counted. Another
            // process's thread (OpenThread): when that process started.
            if let Some(pid) = crate::win32::sync::remote_thread_process(ctx, a[0] as u32) {
                let created = crate::win32::procs::find(pid).map_or(0, |info| crate::win32::clock::filetime_of_us(info.created));
                for (va, value) in [(a[1], created), (a[2], 0), (a[3], 0), (a[4], 0)] {
                    if va != 0 {
                        let _ = memory.write_u64_at(va, value);
                    }
                }
                return Some(1);
            }
            crate::win32::nt::call(ctx, memory, "GetProcessTimes", &[a[0], a[1], a[2], a[3], a[4]])?;
            1
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[derive(Default)]
    struct Sparse(std::collections::BTreeMap<u32, u8>);
    impl GuestMemory for Sparse {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
    }

    #[test]
    fn one_processor_in_one_node() {
        // Git's runtime (MinGW) and rustup ask this at start-up.
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        m.write_u32(0x100, 7).unwrap();
        assert_eq!(call(&ctx, &mut m, "GetNumaHighestNodeNumber", &[0x100]), Some(1));
        assert_eq!(m.read_u32(0x100), Some(0));
        assert_eq!(call(&ctx, &mut m, "GetNumaNodeProcessorMask", &[0, 0x200]), Some(1));
        assert_eq!(m.read_u64(0x200), Some(1));
        assert_eq!(call(&ctx, &mut m, "GetNumaNodeProcessorMask", &[1, 0x200]), Some(0));
        assert_eq!(call(&ctx, &mut m, "GetActiveProcessorCount", &[0xFFFF]), Some(1));
        assert_eq!(call(&ctx, &mut m, "IsThreadAFiber", &[]), Some(0));
        assert_eq!(call(&ctx, &mut m, "GetLargePageMinimum", &[]), Some(0));
        let first = call(&ctx, &mut m, "AddDllDirectory", &[0x300]).unwrap();
        assert_ne!(first, 0);
        assert_ne!(call(&ctx, &mut m, "AddDllDirectory", &[0x300]), Some(first), "a cookie of its own");
    }

    /// GetSystemInfo, the affinity masks, the processor counts, the
    /// logical processor records and the CPU sets, as a 64-bit program
    /// asks for them (`SystemCalls::call`, the way its imports go).
    fn processors_seen(processors: u32) -> Vec<u64> {
        use crate::kernel::pe::ImportName;
        use crate::kernel::syscall::{Args, SystemCalls};
        use crate::win32::nt6::testing::Sparse;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().processors = processors;
        let mut m = Sparse::new(8);
        let run = |m: &mut Sparse, name: &str, args: &[u64]| {
            let outcome = SystemCalls::call(&ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::from_wide(args, true), 0).unwrap();
            outcome.wide.unwrap_or(outcome.value as u64)
        };
        let mut seen = Vec::new();
        // SYSTEM_INFO: dwActiveProcessorMask (8 bytes at 24),
        // dwNumberOfProcessors (at 32).
        run(&mut m, "GetSystemInfo", &[0x1000]);
        seen.push(m.read_u64(0x1000 + 24).unwrap());
        seen.push(m.read_u32(0x1000 + 32).unwrap() as u64);
        assert_eq!(run(&mut m, "GetProcessAffinityMask", &[u64::MAX, 0x2000, 0x2008]), 1);
        seen.push(m.read_u64(0x2000).unwrap());
        seen.push(m.read_u64(0x2008).unwrap());
        seen.push(run(&mut m, "GetActiveProcessorCount", &[0xFFFF]));
        seen.push(run(&mut m, "GetMaximumProcessorCount", &[0]));
        run(&mut m, "GetNumaNodeProcessorMask", &[0, 0x2100]);
        seen.push(m.read_u64(0x2100).unwrap());
        run(&mut m, "GetThreadGroupAffinity", &[u64::MAX - 1, 0x2200]);
        seen.push(m.read_u64(0x2200).unwrap());
        // SYSTEM_LOGICAL_PROCESSOR_INFORMATION (32 bytes each): the cores.
        m.write_u32(0x2300, 0x1000).unwrap();
        assert_eq!(run(&mut m, "GetLogicalProcessorInformation", &[0x3000, 0x2300]), 1);
        let length = m.read_u32(0x2300).unwrap();
        let cores = (0..length / 32).filter(|i| m.read_u32(0x3000 + i * 32 + 8) == Some(0)).count();
        seen.push(cores as u64);
        // GetLogicalProcessorInformationEx(RelationGroup): the active
        // processors of the one group.
        m.write_u32(0x2400, 0x1000).unwrap();
        assert_eq!(run(&mut m, "GetLogicalProcessorInformationEx", &[4, 0x5000, 0x2400]), 1);
        seen.push(m.read_bytes(0x5000 + 8 + 4 + 20 + 1, 1).unwrap()[0] as u64);
        // CPU sets, 32 bytes each.
        m.write_u32(0x2500, 0).unwrap();
        run(&mut m, "GetSystemCpuSetInformation", &[0, 0, 0x2500, 0, 0]);
        seen.push(m.read_u32(0x2500).unwrap() as u64 / 32);
        seen
    }

    #[test]
    fn a_program_is_told_of_the_processors_its_threads_run_on_everywhere_it_asks() {
        // The bare-metal kernel runs a program's threads on all its CPUs
        // at once. Told of one, .NET's CoreCLR allocated for all threads
        // from one context guarded without a locked instruction, and two
        // threads on two CPUs got the same memory for two objects: GC heap
        // corruption (#468). Every way of asking says the same.
        assert_eq!(processors_seen(8), [0xFF, 8, 0xFF, 0xFF, 8, 8, 0xFF, 0xFF, 8, 8, 8]);
        // Threads taking turns (one CPU, OTW_PARALLEL_THREADS=0, the
        // runner without it): one, as before.
        assert_eq!(processors_seen(1), [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1]);
        // One group of 64 at most.
        assert_eq!(processors_seen(200)[..3], [u64::MAX, 64, u64::MAX]);
    }
}
