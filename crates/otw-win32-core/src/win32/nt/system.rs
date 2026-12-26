//! Random bytes, the processors' records and the machine's memory status.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub fn write_random(memory: &mut dyn GuestMemory, va: u64, len: u64) -> Option<()> {
    const PIECE: u64 = 4096;
    let mut piece = [0u8; PIECE as usize];
    let mut done = 0u64;
    while done < len {
        let count = (len - done).min(PIECE) as usize;
        fill_random(&mut piece[..count], (va + done) as u32);
        memory.write_bytes_at(va.checked_add(done)?, &piece[..count])?;
        done += count as u64;
    }
    Some(())
}

/// The processor's cycle counter (0 on another architecture).
pub fn cpu_counter() -> u64 {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: RDTSC is present on every x86_64 processor.
    return unsafe { core::arch::x86_64::_rdtsc() };
    #[cfg(target_arch = "aarch64")]
    // SAFETY: CNTVCT_EL0 is readable in user mode and kernel mode.
    return unsafe {
        let count: u64;
        core::arch::asm!("mrs {}, cntvct_el0", out(reg) count, options(nomem, nostack, preserves_flags));
        count
    };
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    0
}

pub fn fill_random(bytes: &mut [u8], salt: u32) {
    let from_host = std::fs::File::open("/dev/urandom").ok().and_then(|mut file| {
        use std::io::Read;
        file.read_exact(bytes).ok()
    });
    if from_host.is_some() {
        return;
    }
    #[cfg(target_arch = "x86_64")]
    let rdrand = core::arch::x86_64::__cpuid(1).ecx & (1 << 30) != 0;
    static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let calls = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut state = cpu_counter()
        ^ std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos() as u64
        ^ calls.wrapping_mul(0xD6E8_FEB8_6659_FD93)
        ^ (salt as u64).rotate_left(29);
    for chunk in bytes.chunks_mut(8) {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state ^ cpu_counter().rotate_left(17);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        #[cfg(target_arch = "x86_64")]
        if rdrand {
            let mut hardware = 0u64;
            // SAFETY: the CPU says it has RDRAND.
            if unsafe { core::arch::x86_64::_rdrand64_step(&mut hardware) } == 1 {
                z ^= hardware;
            }
        }
        chunk.copy_from_slice(&z.to_le_bytes()[..chunk.len()]);
    }
}

/// GetLogicalProcessorInformationEx's records for `relationship` (0 core,
/// 1 NUMA node, 2 cache, 3 package, 4 group, 0xFFFF all), in the layout of
/// a 64-bit process (`wide`) or a 32-bit one, for the `processors` that
/// GetSystemInfo reports (`processor_count`, #468): a core each, in one
/// package, NUMA node and group, sharing the cache. The C++ runtime's
/// std::thread::hardware_concurrency counts the package's processors;
/// with none, ANGLE's worker pool started no thread and waited on its
/// first shader compile for ever (#64).
pub fn processor_information(relationship: u32, wide: bool, processors: u32) -> Vec<u8> {
    let processors = processors.clamp(1, if wide { 64 } else { 32 });
    let all = crate::win32::processor_mask(processors);
    let mask_size = if wide { 8 } else { 4 };
    // GROUP_AFFINITY: the mask, the group, three reserved words.
    let group_affinity = |out: &mut Vec<u8>, mask: u64| {
        out.extend_from_slice(&mask.to_le_bytes()[..mask_size]);
        out.extend_from_slice(&[0; 8]);
    };
    let record = |kind: u32, mask: u64| -> Vec<u8> {
        let mut body = Vec::new();
        match kind {
            // PROCESSOR_RELATIONSHIP: flags, efficiency class, 20
            // reserved bytes, the group count, then (aligned) the groups.
            0 | 3 => {
                body.extend_from_slice(&[0; 22]);
                body.extend_from_slice(&1u16.to_le_bytes());
                group_affinity(&mut body, mask);
            }
            // NUMA_NODE_RELATIONSHIP: the node, 18 reserved bytes, the
            // group count, the group.
            1 => {
                body.extend_from_slice(&[0; 22]);
                body.extend_from_slice(&1u16.to_le_bytes());
                group_affinity(&mut body, mask);
            }
            // CACHE_RELATIONSHIP: a unified 256 KiB level 2 cache.
            2 => {
                body.extend_from_slice(&[2, 8]);
                body.extend_from_slice(&64u16.to_le_bytes());
                body.extend_from_slice(&(256u32 << 10).to_le_bytes());
                body.extend_from_slice(&0u32.to_le_bytes());
                body.extend_from_slice(&[0; 18]);
                body.extend_from_slice(&1u16.to_le_bytes());
                group_affinity(&mut body, mask);
            }
            // GROUP_RELATIONSHIP: one group of them all.
            _ => {
                body.extend_from_slice(&1u16.to_le_bytes());
                body.extend_from_slice(&1u16.to_le_bytes());
                body.extend_from_slice(&[0; 20]);
                body.extend_from_slice(&[processors as u8, processors as u8]);
                body.extend_from_slice(&[0; 38]);
                body.extend_from_slice(&mask.to_le_bytes()[..mask_size]);
            }
        }
        let mut out = kind.to_le_bytes().to_vec();
        out.extend_from_slice(&(8 + body.len() as u32).to_le_bytes());
        out.extend_from_slice(&body);
        out
    };
    // A core per processor.
    let cores = || (0..processors).flat_map(|i| record(0, 1 << i)).collect::<Vec<u8>>();
    match relationship {
        0xFFFF => {
            let mut out = cores();
            for kind in 1..=4 {
                out.extend(record(kind, all));
            }
            out
        }
        0 => cores(),
        1..=4 => record(relationship, all),
        _ => Vec::new(),
    }
}

/// MEMORYSTATUSEX for a machine of `total` bytes of memory, `free` of
/// them free: its load, physical memory, page file (the memory and 2 GiB
/// more) and a process's virtual memory, totals then what is free.
/// Firefox's stub installer installs 64-bit Firefox only on a machine of
/// more than 2 GiB (`RAM_NEEDED_FOR_64BIT`); told exactly 2 GiB, it
/// installed the 32-bit one (#146).
///
/// The virtual memory is the process's address space, from the lowest to
/// the highest address GetSystemInfo gives (0x10000 to 0x7FFEFFFF in a
/// 32-bit process, to 0x7FFFFFFEFFFF in a 64-bit one, `x64`). Told a
/// 64-bit process had 2 GiB, V8 in Chromium (VS Code) made its code range
/// an eighth of it, 0xFFFC000, no multiple of the allocation granularity,
/// and stopped at its CHECK that it is one (#1983). A large-address-aware
/// 32-bit one's goes to 0xFFFEFFFF: 0xFFFE0000 (`top`, the highest
/// address, measured: testdata/mem1983-windows.txt).
pub(super) fn memory_status_ex(total: u64, free: u64, top: u64) -> Vec<u8> {
    let free = free.min(total);
    let load = if total == 0 { 0 } else { ((total - free) * 100 / total) as u32 };
    let virtual_total = top + 1 - 0x1_0000;
    // Most of it free (Windows: more than half).
    let virtual_free = virtual_total - virtual_total / 4;
    let mut bytes = 64u32.to_le_bytes().to_vec();
    bytes.extend_from_slice(&load.to_le_bytes());
    // The page file's numbers are the commit limit and what of it is not
    // charged (#2341): 2 GiB over the memory where no charge is counted.
    let (limit, charge) = crate::win32::commitcharge::now(total, free);
    for value in [total, free, limit, limit.saturating_sub(charge), virtual_total, virtual_free, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}
