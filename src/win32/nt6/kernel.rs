//! KERNEL32's processor topology, error mode, DLL directories, thread
//! times and fibres as the MinGW and Rust runtimes (Git, rustup) and
//! Python ask at start-up. OTW's machine is the one GetSystemInfo
//! describes: one processor in one NUMA node, no large pages.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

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
        "GetNumaHighestNodeNumber" => {
            let _ = memory.write_u32(p(0), 0);
            1
        }
        "GetNumaNodeProcessorMask" => {
            // (node, &mask): node 0 has the one processor.
            if p(0) as u8 != 0 {
                return Some(0);
            }
            let _ = memory.write_u64(p(1), 1);
            1
        }
        "GetNumaProcessorNode" => {
            let _ = memory.write_bytes(p(1), &[if p(0) as u8 == 0 { 0 } else { 0xFF }]);
            u64::from(p(0) as u8 == 0)
        }
        "GetLargePageMinimum" => 0,
        // (group): ALL_PROCESSOR_GROUPS (0xFFFF) or group 0.
        "GetActiveProcessorCount" | "GetMaximumProcessorCount" => u64::from(p(0) as u16 == 0 || p(0) as u16 == 0xFFFF),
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
            let _ = memory.write_u32(p(2), 0);
            1
        }
        "GetSystemTimeAdjustment" => {
            // 15.625 ms ticks, no adjustment.
            let _ = memory.write_u32(p(0), 156_250);
            let _ = memory.write_u32(p(1), 156_250);
            let _ = memory.write_u32(p(2), 1);
            1
        }
        "GetThreadTimes" => {
            // (thread, &creation, &exit, &kernel, &user): created when the
            // process started; the time it ran is not counted. Another
            // process's thread (OpenThread): when that process started.
            if let Some(pid) = crate::win32::sync::remote_thread_process(ctx, a[0] as u32) {
                let created = crate::win32::procs::find(pid).map_or(0, |info| crate::win32::clock::filetime_of_us(info.created));
                for (va, value) in [(p(1), created), (p(2), 0), (p(3), 0), (p(4), 0)] {
                    if va != 0 {
                        let _ = memory.write_u64(va, value);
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
}
