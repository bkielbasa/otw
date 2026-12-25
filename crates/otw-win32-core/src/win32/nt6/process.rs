//! KERNEL32 and PSAPI: the process's memory use, its shutdown order,
//! memory resource notifications, the processor's layout, volume paths
//! and the console (OTW's processes have none).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{fail, own_process, win32};
use crate::win32::{vmem, ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_BAD_LENGTH: u32 = 24;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_FILENAME_EXCED_RANGE: u32 = 206;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "K32GetProcessMemoryInfo" | "GetProcessMemoryInfo" | "K32QueryWorkingSet" | "QueryWorkingSet" => 3,
        "GetConsoleScreenBufferInfo" | "GetConsoleScreenBufferInfoEx" => 2,
        "SetProcessShutdownParameters" | "GetProcessShutdownParameters" => 2,
        "GetVolumePathNameW" | "GetVolumePathNameA" => 3,
        "GetLogicalProcessorInformation" => 2,
        "CreateMemoryResourceNotification" => 1,
        "QueryMemoryResourceNotification" => 2,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    Some(match name {
        // (process, counters, size)
        "K32GetProcessMemoryInfo" | "GetProcessMemoryInfo" => {
            match own_process(ctx, a[0]) {
                Some(true) => {}
                // Other processes' memory is theirs to tell.
                Some(false) => return Some(fail(ctx, ERROR_ACCESS_DENIED)),
                None => return Some(fail(ctx, ERROR_INVALID_HANDLE)),
            }
            let size = memory.ptr_size();
            let (basic, extended) = (8 + 8 * size, 8 + 9 * size);
            if p(2) < basic {
                return Some(fail(ctx, ERROR_INSUFFICIENT_BUFFER));
            }
            let counters = counters(ctx, memory);
            let bytes = counters.bytes(size, p(2) >= extended);
            // The buffers here are whole: a 64-bit program's may be above
            // 4 GiB (#1963).
            let _ = memory.write_bytes_at(a[1], &bytes);
            1
        }
        // (process, buffer, size): PSAPI_WORKING_SET_INFORMATION, the
        // number of entries then one per page.
        "K32QueryWorkingSet" | "QueryWorkingSet" => {
            match own_process(ctx, a[0]) {
                Some(true) => {}
                Some(false) => return Some(fail(ctx, ERROR_ACCESS_DENIED)),
                None => return Some(fail(ctx, ERROR_INVALID_HANDLE)),
            }
            let size = memory.ptr_size();
            if p(2) < size {
                return Some(fail(ctx, ERROR_BAD_LENGTH));
            }
            let pages = vmem::working_set(ctx, memory, true);
            let _ = memory.write_ptr_at(a[1], pages.len() as u64);
            if (p(2) as u64) < size as u64 * (pages.len() as u64 + 1) {
                return Some(fail(ctx, ERROR_BAD_LENGTH));
            }
            let mut bytes = Vec::with_capacity(pages.len() * size as usize);
            for page in &pages {
                bytes.extend_from_slice(&working_set_entry(page).to_le_bytes()[..size as usize]);
            }
            let _ = memory.write_bytes_at(a[1] + u64::from(size), &bytes);
            1
        }
        // A process OTW starts has no console.
        "GetConsoleScreenBufferInfo" | "GetConsoleScreenBufferInfoEx" => fail(ctx, ERROR_INVALID_HANDLE),
        "SetProcessShutdownParameters" => {
            // Levels 0x000-0x0FF and 0x400-0x4FF are the system's.
            if !(0x100..=0x3FF).contains(&p(0)) || p(1) & !1 != 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            ctx.shared.borrow_mut().nt6.shutdown = Some((p(0), p(1)));
            1
        }
        "GetProcessShutdownParameters" => {
            let (level, flags) = ctx.shared.borrow().nt6.shutdown.unwrap_or((0x280, 0));
            let _ = memory.write_u32_at(a[0], level);
            let _ = memory.write_u32_at(a[1], flags);
            1
        }
        // (path, buffer, length in characters)
        "GetVolumePathNameW" | "GetVolumePathNameA" => {
            let wide = name.ends_with('W');
            let path = super::read_text_at(memory, a[0], wide);
            if path.is_empty() {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let current = current_drive(ctx, memory);
            let root = volume_root(&path, current);
            if super::text_units(&root, wide) + 1 > p(2) {
                return Some(fail(ctx, ERROR_FILENAME_EXCED_RANGE));
            }
            super::write_text_at(memory, a[1], &root, wide);
            1
        }
        // (buffer, &length): one entry per relationship.
        "GetLogicalProcessorInformation" => {
            let entries = processor_information(memory.ptr_size(), crate::win32::processor_count(ctx, memory.ptr_size() == 8));
            let needed = entries.len() as u32;
            let room = memory.read_u32_at(a[1]).unwrap_or(0);
            let _ = memory.write_u32_at(a[1], needed);
            if a[0] == 0 || room < needed {
                return Some(fail(ctx, ERROR_INSUFFICIENT_BUFFER));
            }
            let _ = memory.write_bytes_at(a[0], &entries);
            1
        }
        // (type): LowMemoryResourceNotification 0, High 1. An event:
        // OTW's processes have the memory GlobalMemoryStatusEx tells of,
        // plenty, so the high-memory one is signaled and the low one not.
        "CreateMemoryResourceNotification" => {
            if p(0) > 1 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            win32(ctx, memory, "KERNEL32.dll", "CreateEventW", &[0, 1, p(0), 0]) as u64 // guard: values (the notification's type, 0 or 1)
        }
        "QueryMemoryResourceNotification" => {
            if a[1] == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let state = win32(ctx, memory, "KERNEL32.dll", "WaitForSingleObject", &[p(0), 0]);
            if state == u32::MAX {
                return Some(fail(ctx, ERROR_INVALID_HANDLE));
            }
            let _ = memory.write_u32_at(a[1], u32::from(state == 0));
            1
        }
        _ => return None,
    })
}

/// PROCESS_MEMORY_COUNTERS(_EX) values.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub page_faults: u32,
    pub peak_working_set: u64,
    pub working_set: u64,
    pub private: u64,
    pub peak_private: u64,
}

impl Counters {
    /// The structure in the process's layout (`size`: pointer size), with
    /// PrivateUsage when `extended`.
    pub fn bytes(&self, size: u32, extended: bool) -> Vec<u8> {
        let total = if extended { 8 + 9 * size } else { 8 + 8 * size };
        let mut bytes = total.to_le_bytes().to_vec();
        bytes.extend_from_slice(&self.page_faults.to_le_bytes());
        // Peak and current working set, the paged and non-paged pool
        // quotas (OTW has no kernel pools), page-file use (the commit
        // charge) and its peak, then PrivateUsage.
        let mut fields = vec![self.peak_working_set, self.working_set, 0, 0, 0, 0, self.private, self.peak_private];
        if extended {
            fields.push(self.private);
        }
        for value in fields {
            bytes.extend_from_slice(&value.to_le_bytes()[..size as usize]);
        }
        bytes
    }
}

/// The process's memory counters now, and the peaks so far.
fn counters(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Counters {
    let (working_set, private) = vmem::working_set_size(ctx, memory);
    let mut shared = ctx.shared.borrow_mut();
    let peak = &mut shared.nt6.peak;
    peak.0 = peak.0.max(working_set);
    peak.1 = peak.1.max(private);
    Counters {
        // Each page came in once: OTW counts no faults beyond that.
        page_faults: (peak.0 / 0x1000) as u32,
        peak_working_set: peak.0,
        working_set,
        private,
        peak_private: peak.1,
    }
}

/// A PSAPI_WORKING_SET_BLOCK: protection (bits 0-4), share count (5-7),
/// shared (8), the page's address (12-).
pub fn working_set_entry(page: &vmem::WorkingPage) -> u64 {
    // PAGE_* to the memory manager's protection codes.
    let code = match page.protect & 0xFF {
        0x02 => 1,
        0x10 => 2,
        0x20 => 3,
        0x04 => 4,
        0x08 => 5,
        0x40 => 6,
        0x80 => 7,
        _ => 0,
    };
    let shared = if page.shared { 1 << 8 | 1 << 5 } else { 0 };
    (page.page & !0xFFF) | shared | code
}

/// The current directory's drive letter.
fn current_drive(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> char {
    let scratch = super::alloc(ctx, 520);
    let length = win32(ctx, memory, "KERNEL32.dll", "GetCurrentDirectoryA", &[260, scratch]);
    let drive = if length >= 2 { memory.read_bytes(scratch, 1).map(|b| b[0] as char).unwrap_or('C') } else { 'C' };
    ctx.shared.borrow_mut().heap.free(scratch);
    if drive.is_ascii_alphabetic() { drive.to_ascii_uppercase() } else { 'C' }
}

/// The root of the volume a path is on: its drive (`C:\`) or network
/// share (`\\server\share\`). OTW mounts no volumes inside folders.
pub fn volume_root(path: &str, current_drive: char) -> String {
    let path = path.replace('/', "\\");
    let path = path.strip_prefix(r"\\?\UNC\").map(|rest| format!(r"\\{rest}")).unwrap_or(path);
    let path = path.strip_prefix(r"\\?\").or_else(|| path.strip_prefix(r"\\.\")).map(str::to_owned).unwrap_or(path);
    if let Some(rest) = path.strip_prefix(r"\\") {
        let mut parts = rest.split('\\').filter(|p| !p.is_empty());
        if let (Some(server), Some(share)) = (parts.next(), parts.next()) {
            return format!(r"\\{server}\{share}\");
        }
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return format!(r"{}:\", (bytes[0] as char).to_ascii_uppercase());
    }
    format!(r"{current_drive}:\")
}

/// One processor cache, from CPUID's deterministic cache parameters
/// (leaf 4, or 0x8000001D on AMD): level, associativity, line size,
/// size and type (PROCESSOR_CACHE_TYPE: 0 unified, 1 instruction,
/// 2 data). None for the end of the list.
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
pub fn decode_cache(eax: u32, ebx: u32, ecx: u32) -> Option<(u8, u8, u16, u32, u32)> {
    let kind = match eax & 0x1F {
        0 => return None,
        1 => 2,
        2 => 1,
        _ => 0,
    };
    let level = ((eax >> 5) & 7) as u8;
    let line = (ebx & 0xFFF) + 1;
    let partitions = ((ebx >> 12) & 0x3FF) + 1;
    let ways = (ebx >> 22) + 1;
    let sets = ecx + 1;
    let fully_associative = eax & (1 << 9) != 0;
    let associativity = if fully_associative { 0xFF } else { ways.min(0xFF) as u8 };
    Some((level, associativity, line as u16, ways * partitions * line * sets, kind))
}

/// The processor's caches, as CPUID describes them (or typical x86-style
/// cache descriptors on non-x86_64 targets).
fn caches() -> Vec<(u8, u8, u16, u32, u32)> {
    #[cfg(target_arch = "x86_64")]
    {
        let vendor = core::arch::x86_64::__cpuid(0);
        let amd = vendor.ebx == 0x6874_7541; // "Auth"enticAMD
        let leaf = if amd { 0x8000_001D } else { 4 };
        let highest = if amd { core::arch::x86_64::__cpuid(0x8000_0000).eax } else { vendor.eax };
        if highest < leaf {
            return Vec::new();
        }
        (0..8)
            .map_while(|index| {
                let r = core::arch::x86_64::__cpuid_count(leaf, index);
                decode_cache(r.eax, r.ebx, r.ecx)
            })
            .collect()
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        vec![
            (1, 8, 64, 32 * 1024, 2),
            (1, 8, 64, 32 * 1024, 1),
            (2, 8, 64, 512 * 1024, 0),
        ]
    }
}

/// SYSTEM_LOGICAL_PROCESSOR_INFORMATION entries for the `processors` OTW
/// runs the program's threads on (GetSystemInfo's, #468): a core each,
/// their package, NUMA node and caches. `size`: the process's pointer
/// size.
pub fn processor_information(size: u32, processors: u32) -> Vec<u8> {
    processor_entries(size, &caches(), processors)
}

pub fn processor_entries(size: u32, caches: &[(u8, u8, u16, u32, u32)], processors: u32) -> Vec<u8> {
    let processors = processors.clamp(1, if size == 8 { 64 } else { 32 });
    let all = crate::win32::processor_mask(processors);
    let entry = |mask: u64, relationship: u32, data: [u8; 16]| {
        let mut bytes = mask.to_le_bytes()[..size as usize].to_vec(); // ProcessorMask
        bytes.extend_from_slice(&relationship.to_le_bytes());
        if size == 8 {
            bytes.extend_from_slice(&[0; 4]);
        }
        bytes.extend_from_slice(&data);
        bytes
    };
    // RelationProcessorCore (Flags 0: one thread per core) for each, the
    // NUMA node (0), the caches, the package.
    let mut out: Vec<u8> = (0..processors).flat_map(|i| entry(1 << i, 0, [0; 16])).collect();
    out.extend(entry(all, 1, [0; 16]));
    for &(level, associativity, line, cache_size, kind) in caches {
        // CACHE_DESCRIPTOR: Level, Associativity, LineSize, Size, Type.
        let mut data = [0u8; 16];
        data[0] = level;
        data[1] = associativity;
        data[2..4].copy_from_slice(&line.to_le_bytes());
        data[4..8].copy_from_slice(&cache_size.to_le_bytes());
        data[8..12].copy_from_slice(&kind.to_le_bytes());
        out.extend(entry(all, 2, data));
    }
    out.extend(entry(all, 3, [0; 16]));
    out
}

#[cfg(test)]
mod high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::testing::{call, last_error, wide, x64};
    use super::*;

    #[test]
    fn memory_counters_have_both_layouts() {
        let counters = Counters { page_faults: 7, peak_working_set: 0x5000, working_set: 0x4000, private: 0x3000, peak_private: 0x3800 };
        let x64 = counters.bytes(8, true);
        assert_eq!(x64.len(), 80);
        assert_eq!(&x64[0..8], &[80, 0, 0, 0, 7, 0, 0, 0]);
        assert_eq!(u64::from_le_bytes(x64[8..16].try_into().unwrap()), 0x5000);
        assert_eq!(u64::from_le_bytes(x64[16..24].try_into().unwrap()), 0x4000);
        assert_eq!(u64::from_le_bytes(x64[56..64].try_into().unwrap()), 0x3000); // PagefileUsage
        assert_eq!(u64::from_le_bytes(x64[64..72].try_into().unwrap()), 0x3800);
        assert_eq!(u64::from_le_bytes(x64[72..80].try_into().unwrap()), 0x3000); // PrivateUsage
        let x86 = counters.bytes(4, false);
        assert_eq!(x86.len(), 40);
        assert_eq!(x86[0], 40);
    }

    #[test]
    fn memory_counters_count_the_heap_and_keep_peaks() {
        let (ctx, mut memory) = x64();
        let block = ctx.shared.borrow_mut().heap.alloc(0x3000).unwrap();
        assert_eq!(call(&ctx, &mut memory, "K32GetProcessMemoryInfo", &[u64::MAX, 0x1000, 80]), 1);
        let working = memory.read_u64(0x1000 + 16).unwrap();
        assert!(working >= 0x3000, "{working:#x}");
        assert_eq!(memory.read_u64(0x1000 + 72), Some(working)); // all private
        ctx.shared.borrow_mut().heap.free(block);
        assert_eq!(call(&ctx, &mut memory, "GetProcessMemoryInfo", &[u64::MAX, 0x1000, 72]), 1);
        assert!(memory.read_u64(0x1000 + 16).unwrap() < working);
        assert_eq!(memory.read_u64(0x1000 + 8), Some(working)); // the peak stays
        // Too small; not a process.
        assert_eq!(call(&ctx, &mut memory, "K32GetProcessMemoryInfo", &[u64::MAX, 0x1000, 40]), 0);
        assert_eq!(last_error(&ctx), ERROR_INSUFFICIENT_BUFFER);
        assert_eq!(call(&ctx, &mut memory, "K32GetProcessMemoryInfo", &[0x1234, 0x1000, 80]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_HANDLE);
    }

    #[test]
    fn working_set_lists_pages_after_their_count() {
        let (ctx, mut memory) = x64();
        ctx.shared.borrow_mut().heap.alloc(0x2000).unwrap();
        // Too small: the count, ERROR_BAD_LENGTH.
        assert_eq!(call(&ctx, &mut memory, "K32QueryWorkingSet", &[u64::MAX, 0x1000, 8]), 0);
        assert_eq!(last_error(&ctx), ERROR_BAD_LENGTH);
        let count = memory.read_u64(0x1000).unwrap();
        assert!(count >= 2);
        assert_eq!(call(&ctx, &mut memory, "K32QueryWorkingSet", &[u64::MAX, 0x1000, 8 * (count + 1)]), 1);
        let first = memory.read_u64(0x1008).unwrap();
        assert_eq!(first & 0x1F, 4); // read/write
        assert_eq!(first & 0x100, 0); // private
        assert!(first >> 12 >= u64::from(crate::kernel::memory::HEAP_BASE) >> 12);
    }

    #[test]
    fn working_set_entries_encode_protection_and_sharing() {
        let page = vmem::WorkingPage { page: 0x40_1000, protect: 0x20, shared: true };
        assert_eq!(working_set_entry(&page), 0x40_1000 | 0x100 | 0x20 | 3);
        let page = vmem::WorkingPage { page: 0x1_2345_6000, protect: 0x04, shared: false };
        assert_eq!(working_set_entry(&page), 0x1_2345_6004);
    }

    #[test]
    fn shutdown_levels_are_the_applications_range() {
        let (ctx, mut memory) = x64();
        assert_eq!(call(&ctx, &mut memory, "GetProcessShutdownParameters", &[0x100, 0x104]), 1);
        assert_eq!(memory.read_u32(0x100), Some(0x280));
        assert_eq!(call(&ctx, &mut memory, "SetProcessShutdownParameters", &[0x4FF, 0]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
        assert_eq!(call(&ctx, &mut memory, "SetProcessShutdownParameters", &[0x3FF, 1]), 1);
        call(&ctx, &mut memory, "GetProcessShutdownParameters", &[0x100, 0x104]);
        assert_eq!((memory.read_u32(0x100), memory.read_u32(0x104)), (Some(0x3FF), Some(1)));
    }

    #[test]
    fn volume_roots() {
        assert_eq!(volume_root(r"C:\Users\me\AppData", 'D'), r"C:\");
        assert_eq!(volume_root("d:/x", 'C'), r"D:\");
        assert_eq!(volume_root(r"\\?\E:\long\path", 'C'), r"E:\");
        assert_eq!(volume_root(r"\\server\share\dir\file", 'C'), r"\\server\share\");
        assert_eq!(volume_root(r"\\?\UNC\server\share\dir", 'C'), r"\\server\share\");
        assert_eq!(volume_root(r"relative\file", 'D'), r"D:\");
        assert_eq!(volume_root(r"\rooted", 'C'), r"C:\");
    }

    #[test]
    fn volume_path_fits_or_fails() {
        let (ctx, mut memory) = x64();
        let _ = memory.write_bytes(0x100, &wide(r"C:\Program Files\Mozilla Firefox\firefox.exe"));
        assert_eq!(call(&ctx, &mut memory, "GetVolumePathNameW", &[0x100, 0x400, 4]), 1);
        assert_eq!(super::super::testing::read_wide(&mut memory, 0x400), r"C:\");
        assert_eq!(call(&ctx, &mut memory, "GetVolumePathNameW", &[0x100, 0x400, 3]), 0);
        assert_eq!(last_error(&ctx), ERROR_FILENAME_EXCED_RANGE);
    }

    #[test]
    fn no_console() {
        let (ctx, mut memory) = x64();
        assert_eq!(call(&ctx, &mut memory, "GetConsoleScreenBufferInfo", &[u64::MAX - 10, 0x100]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_HANDLE);
    }

    #[test]
    fn caches_decode_from_cpuid() {
        // An 8-way 32 KiB L1 data cache with 64-byte lines, 64 sets.
        let eax = 1 | 1 << 5;
        let ebx = 63 | 7 << 22;
        assert_eq!(decode_cache(eax, ebx, 63), Some((1, 8, 64, 32 * 1024, 2)));
        // A unified L3, 12 MiB, 16-way, 12288 sets.
        assert_eq!(decode_cache(3 | 3 << 5, 63 | 15 << 22, 12287), Some((3, 16, 64, 12 * 1024 * 1024, 0)));
        assert_eq!(decode_cache(0, 0, 0), None);
    }

    #[test]
    fn processor_information_entries() {
        let caches = [(1, 8, 64, 32768, 2), (2, 4, 64, 262144, 0)];
        let bytes = processor_entries(8, &caches, 1);
        assert_eq!(bytes.len(), 32 * 5);
        let relationships: Vec<u32> = bytes.chunks(32).map(|e| u32::from_le_bytes(e[8..12].try_into().unwrap())).collect();
        assert_eq!(relationships, [0, 1, 2, 2, 3]);
        assert_eq!(u64::from_le_bytes(bytes[0..8].try_into().unwrap()), 1);
        assert_eq!(&bytes[64 + 16..64 + 20], &[1, 8, 64, 0]);
        assert_eq!(processor_entries(4, &caches, 1).len(), 24 * 5);
        // Asking for the size first.
        let (ctx, mut memory) = x64();
        let _ = memory.write_u32(0x100, 0);
        assert_eq!(call(&ctx, &mut memory, "GetLogicalProcessorInformation", &[0, 0x100]), 0);
        assert_eq!(last_error(&ctx), ERROR_INSUFFICIENT_BUFFER);
        let needed = memory.read_u32(0x100).unwrap();
        assert_eq!(needed % 32, 0);
        assert_eq!(call(&ctx, &mut memory, "GetLogicalProcessorInformation", &[0x1000, 0x100]), 1);
    }
}
