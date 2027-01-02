//! What a program reads in its PEB and in KUSER_SHARED_DATA itself,
//! without a call (#2908).
//!
//! System Informer links its C runtime against its own stand-ins for
//! KERNEL32's functions: its GetProcessHeap is the PEB's ProcessHeap, read
//! directly. With nothing there the runtime's start found no heap and the
//! program failed fast (`__fastfail(7)`) 40 calls in. It then reads the
//! processors from KUSER_SHARED_DATA.
//!
//! (Not here: the PEB's Ldr, the list of loaded modules, which it walks
//! next; #2908's follow-up.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

/// The process's default heap, as GetProcessHeap names it.
pub const PROCESS_HEAP: u32 = 0x0050_0001;

/// Where the PEB keeps ProcessHeap.
pub const fn process_heap_offset(x64: bool) -> u32 {
    if x64 { 0x30 } else { 0x18 }
}

/// The PEB of the running process and whether it is a 64-bit one (none
/// for a Windows 95 program, whose KERNEL32 keeps no NT PEB).
fn peb(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<(u32, bool)> {
    let teb = memory.current_tib();
    if memory.ptr_size() == 8 {
        let peb = memory.read_u64(teb + 0x60).filter(|&p| p != 0 && p >> 32 == 0)? as u32;
        return Some((peb, true));
    }
    if !ctx.shared.borrow().needs_nt {
        return None;
    }
    Some((memory.read_u32(teb + 0x30).filter(|&p| p != 0)?, false))
}

/// KUSER_SHARED_DATA's ActiveProcessorCount (a ULONG) and ActiveGroupCount
/// (a USHORT). System Informer takes its processors from the basic system
/// information only when the page says one group of 1..=64 processors;
/// with zeroes there it asked NtQuerySystemInformationEx for the groups.
pub const ACTIVE_PROCESSOR_COUNT: u32 = 0x3C0;
pub const ACTIVE_GROUP_COUNT: u32 = 0x3C4;

/// Fill the fields, as the process starts.
pub fn install(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let Some((peb, x64)) = peb(ctx, memory) else { return };
    let _ = memory.write_ptr(peb + process_heap_offset(x64), u64::from(PROCESS_HEAP));
    // The processors the process is told of everywhere else, in the one
    // group OTW has.
    let page = crate::kernel::memory::SHARED_USER_DATA;
    let processors = crate::win32::processors::processor_count(ctx, x64);
    let _ = memory.write_u32(page + ACTIVE_PROCESSOR_COUNT, processors);
    let _ = memory.write_bytes(page + ACTIVE_GROUP_COUNT, &1u16.to_le_bytes());
    let mut clock_page = [0u8; crate::kernel::shared_clock::TICK_COUNT_OFFSET + 12];
    crate::kernel::shared_clock::write_to_slice(&mut clock_page, crate::win32::clock::shared_clock());
    let _ = memory.write_bytes(page + 4, &clock_page[4..0x02C]);
    let tick_at = crate::kernel::shared_clock::TICK_COUNT_OFFSET;
    let _ = memory.write_bytes(page + tick_at as u32, &clock_page[tick_at..tick_at + 12]);
}

#[cfg(test)]
#[path = "pebfields_tests.rs"]
mod tests;
