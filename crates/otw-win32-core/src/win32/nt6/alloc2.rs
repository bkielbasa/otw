//! KERNEL32's `VirtualAlloc2` (Windows 10): `VirtualAllocEx` with
//! extended parameters, of which the one programs use is
//! `MemExtendedParameterAddressRequirements`: the lowest and highest
//! address the region may take and its alignment. Firefox's function
//! interceptor reserves its trampolines with it, within 2 GiB of the code
//! it hooks (and takes what it returns, even a failure, rather than
//! searching itself), so the search has to be real.
//!
//! The search walks the address space as `VirtualQuery` describes it,
//! from the lowest address up, and reserves the first free run that fits
//! at the alignment asked for. It covers the low 4 GiB, where OTW puts
//! images and the memory near them; above that it tries the address the
//! range starts at. Another process's memory is searched and reserved the
//! same way, by asking it (`remote`).
//!
//! Placeholders (`MEM_RESERVE_PLACEHOLDER`, `MEM_REPLACE_PLACEHOLDER`) are
//! `vmem::placeholders`' (#2801); in another process they fail with
//! ERROR_NOT_SUPPORTED, and so do partitions and AWE regions, which OTW
//! has not. It has one NUMA node, 0.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{fail, own_process};
use crate::win32::vmem::{self, placeholders};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_PARAMETER: u32 = 87;

const MEM_RESERVE: u32 = 0x2000;
use placeholders::{MEM_REPLACE_PLACEHOLDER, MEM_RESERVE_PLACEHOLDER};
const MEM_FREE: u32 = 0x1_0000;

/// MEM_EXTENDED_PARAMETER_TYPE.
const ADDRESS_REQUIREMENTS: u64 = 1;
const NUMA_NODE: u64 = 2;
const PARTITION_HANDLE: u64 = 3;
const USER_PHYSICAL_HANDLE: u64 = 4;
const ATTRIBUTE_FLAGS: u64 = 5;

const GRANULARITY: u64 = 0x1_0000;
const PAGE: u64 = 0x1000;
/// The top of a 64-bit process's user space (inclusive).
const USER_SPACE_TOP: u64 = 0x7FFF_FFFE_FFFF;
/// A 32-bit process's: 2 GiB, or 4 GiB under WOW64 for one that is large
/// address aware.
const SMALL_ADDRESS_TOP: u64 = 0x7FFE_FFFF;
const LARGE_ADDRESS_TOP: u64 = 0xFFFE_FFFF;
/// The search covers the low 4 GiB.
const LOW_TOP: u64 = 0xFFFF_FFFF;

/// Where a region may go: [lowest, highest] (highest inclusive, as in
/// MEM_ADDRESS_REQUIREMENTS) and its alignment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Requirements {
    pub lowest: u64,
    pub highest: u64,
    pub alignment: u64,
}

impl Requirements {
    fn any(&self) -> bool {
        self.lowest != 0 || self.highest != 0 || self.alignment != 0
    }
}

/// The extended parameters (`count` of them at `at`, 16 bytes each in
/// 32-bit and 64-bit processes alike): the address requirements, or the
/// Win32 error they earn. `top` is the highest user address (inclusive).
/// The parameters and the requirements they point to at their whole
/// addresses: a 64-bit program's may be above 4 GiB (#2152).
pub fn parameters(memory: &mut dyn GuestMemory, at: u64, count: u32, top: u64) -> Result<Requirements, u32> {
    let mut found = Requirements { lowest: 0, highest: 0, alignment: 0 };
    if count != 0 && at == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let mut seen = 0u32;
    for index in 0..count.min(64) {
        let entry = at + u64::from(index) * 16;
        let kind = memory.read_u64_at(entry).ok_or(ERROR_INVALID_PARAMETER)? & 0xFF;
        let value = memory.read_u64_at(entry + 8).ok_or(ERROR_INVALID_PARAMETER)?;
        // Each type at most once.
        if kind >= 32 || seen & (1 << kind) != 0 {
            return Err(ERROR_INVALID_PARAMETER);
        }
        seen |= 1 << kind;
        match kind {
            ADDRESS_REQUIREMENTS => {
                // MEM_ADDRESS_REQUIREMENTS: two pointers and a SIZE_T.
                let pointer = if memory.ptr_size() == 8 { value } else { u64::from(value as u32) };
                let width = u64::from(memory.ptr_size());
                let mut field = |index: u64| memory.read_ptr_at(pointer + index * width).ok_or(ERROR_INVALID_PARAMETER);
                let (lowest, highest, alignment) = (field(0)?, field(1)?, field(2)?);
                if alignment != 0 && (!alignment.is_power_of_two() || alignment < GRANULARITY) {
                    return Err(ERROR_INVALID_PARAMETER);
                }
                if lowest != 0 && (lowest >= top || lowest % GRANULARITY != 0) {
                    return Err(ERROR_INVALID_PARAMETER);
                }
                if highest != 0 && (highest > top || highest <= lowest || (highest + 1) % PAGE != 0) {
                    return Err(ERROR_INVALID_PARAMETER);
                }
                found = Requirements { lowest, highest, alignment };
            }
            // The one node there is.
            NUMA_NODE if value as u32 == 0 => {}
            NUMA_NODE => return Err(ERROR_INVALID_PARAMETER),
            PARTITION_HANDLE | USER_PHYSICAL_HANDLE => return Err(ERROR_NOT_SUPPORTED),
            // Large or non-paged pages: OTW's pages are all one kind.
            ATTRIBUTE_FLAGS => {}
            _ => return Err(ERROR_INVALID_PARAMETER),
        }
    }
    Ok(found)
}

/// An address space as the search sees it.
pub trait Space {
    /// The run `address` is in: where it starts, how long it is, and
    /// whether it is free.
    fn query(&mut self, address: u64) -> Option<(u64, u64, bool)>;
    /// Reserve the region at `address`: its base, or the Win32 error.
    fn reserve(&mut self, address: u64) -> Result<u64, u32>;
}

/// The lowest address in `wanted` where `size` bytes fit in a free run,
/// at its alignment, reserved there.
pub fn search(wanted: Requirements, size: u64, space: &mut dyn Space) -> Result<u64, u32> {
    let align = wanted.alignment.max(GRANULARITY);
    let size = (size.max(1) + PAGE - 1) & !(PAGE - 1);
    let highest = if wanted.highest == 0 { USER_SPACE_TOP } else { wanted.highest };
    let up = |address: u64| (address + align - 1) & !(align - 1);
    let mut candidate = up(wanted.lowest.max(GRANULARITY));
    for _ in 0..0x1_0000 {
        let Some(end) = candidate.checked_add(size - 1) else { break };
        if end > highest {
            break;
        }
        // A used run is stepped over; at a free address the reservation
        // is tried (it fails where the free run is too short: `query`
        // may not know how far a free run goes). Above the low 4 GiB it
        // does: a run too short is stepped over whole (#1995: the 4 GiB
        // aligned there may be taken by a reservation of V8's).
        let (start, length, free) = space.query(candidate).ok_or(ERROR_NOT_ENOUGH_MEMORY)?;
        let short = candidate > LOW_TOP && start.saturating_add(length) < end.saturating_add(1);
        if free && !short {
            if let Ok(address) = space.reserve(candidate) {
                return Ok(address);
            }
        }
        let next = if free && !short { candidate + align } else { start.saturating_add(length).max(candidate + PAGE) };
        candidate = up(next);
    }
    Err(ERROR_NOT_ENOUGH_MEMORY)
}

/// This process's address space.
struct Local<'a> {
    ctx: &'a ApiContext,
    memory: &'a mut dyn GuestMemory,
    size: u64,
    kind: u32,
    protect: u32,
}

impl Space for Local<'_> {
    fn query(&mut self, address: u64) -> Option<(u64, u64, bool)> {
        if address > LOW_TOP {
            // A high reservation (to its next run), a free run, or
            // something else of OTW's: a page used.
            let values = vmem::query_high(self.ctx, address).or_else(|| vmem::free_query_high(self.ctx, self.memory, address));
            return Some(values.map_or((address & !(PAGE - 1), PAGE, false), |v| (v[0], v[3], v[4] == u64::from(MEM_FREE))));
        }
        let values = vmem::query(self.ctx, self.memory, address as u32);
        Some((values[0] as u64, values[3] as u64, values[4] == MEM_FREE))
    }

    fn reserve(&mut self, address: u64) -> Result<u64, u32> {
        let args = [address, self.size, self.kind as u64, self.protect as u64];
        match allocate(self.ctx, self.memory, "VirtualAlloc", &args) {
            0 => Err(self.ctx.shared.borrow().last_error),
            base => Ok(base),
        }
    }
}

/// Another process's, asked of it (the caller's `ctx` and `memory`: it
/// serves what is asked of its own process meanwhile, #1533).
struct Remote<'a> {
    ctx: &'a ApiContext,
    memory: &'a mut dyn GuestMemory,
    pid: u32,
    size: u64,
    kind: u32,
    protect: u32,
}

impl Space for Remote<'_> {
    fn query(&mut self, address: u64) -> Option<(u64, u64, bool)> {
        use crate::win32::remote::{ask, Reply, Request};
        match ask(self.ctx, self.memory, self.pid, Request::Query { address })? {
            // MEMORY_BASIC_INFORMATION of a 64- or 32-bit process.
            Reply::Bytes(b) if b.len() >= 48 => {
                let at = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
                let state = u32::from_le_bytes(b[32..36].try_into().unwrap());
                Some((at(0), at(24), state == MEM_FREE))
            }
            Reply::Bytes(b) if b.len() >= 20 => {
                let at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
                Some((at(0) as u64, at(12) as u64, at(16) == MEM_FREE))
            }
            _ => None,
        }
    }

    fn reserve(&mut self, address: u64) -> Result<u64, u32> {
        use crate::win32::remote::{ask, Reply, Request};
        match ask(self.ctx, self.memory, self.pid, Request::Alloc { address, size: self.size, kind: self.kind, protect: self.protect }) {
            Some(Reply::Value(base)) => Ok(base),
            Some(Reply::Failed(code)) => Err(code),
            _ => Err(ERROR_NOT_ENOUGH_MEMORY),
        }
    }
}

/// VirtualAlloc or VirtualAllocEx (`name`; VirtualFree for `fiber`) of a
/// 64-bit process (`nt`) or a 32-bit one (KERNEL32's): the address, or 0
/// with the last error set.
pub(super) fn allocate(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u64 {
    if ctx.shared.borrow().x64 {
        return crate::win32::nt::call(ctx, memory, name, args).and_then(|o| o.wide).unwrap_or(0);
    }
    let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
    u64::from(super::win32(ctx, memory, "KERNEL32.dll", name, &narrow))
}

/// The process's highest user address (inclusive): a 64-bit process's,
/// or a 32-bit one's under WOW64, 2 GiB, or 4 GiB for an image marked
/// IMAGE_FILE_LARGE_ADDRESS_AWARE.
pub(crate) fn user_top(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u64 {
    if ctx.shared.borrow().x64 {
        return USER_SPACE_TOP;
    }
    let base = ctx.image_base;
    let header = if base == 0 { None } else { memory.read_u32(base + 0x3C) };
    // The file header's Characteristics.
    let characteristics = header.and_then(|h| memory.read_bytes(base.wrapping_add(h).wrapping_add(22), 2)).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
    if characteristics & 0x20 != 0 {
        LARGE_ADDRESS_TOP
    } else {
        SMALL_ADDRESS_TOP
    }
}

/// This process's address space, for a placeholder.
struct Held<'a>(Local<'a>);

impl Space for Held<'_> {
    fn query(&mut self, address: u64) -> Option<(u64, u64, bool)> {
        self.0.query(address)
    }

    fn reserve(&mut self, address: u64) -> Result<u64, u32> {
        placeholders::hold(self.0.ctx, self.0.memory, address, self.0.size)
    }
}

/// VirtualAlloc2 of a placeholder in this process: one reserved, or one
/// replaced (`vmem::placeholders`, #2801). `top` is the highest user
/// address.
#[allow(clippy::too_many_arguments)]
fn placeholder(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64, size: u64, kind: u32, protect: u32, wanted: Requirements, top: u64) -> Result<u64, u32> {
    if kind & MEM_RESERVE_PLACEHOLDER == 0 {
        // (Replaced where it is: there is no place to look for.)
        if wanted.any() {
            return Err(ERROR_INVALID_PARAMETER);
        }
        return placeholders::replace(ctx, memory, address, size, kind, protect);
    }
    if placeholders::refused(size, kind, protect) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if address != 0 {
        return placeholders::hold(ctx, memory, address, size);
    }
    let highest = if wanted.highest == 0 { top } else { wanted.highest };
    let mut space = Held(Local { ctx, memory, size, kind, protect });
    // Above 4 GiB, where Windows puts a 64-bit process's and there is room
    // (V8 reserves a table of half a GiB at a time); below only where the
    // requirements want it there.
    if highest > LOW_TOP {
        let above = Requirements { lowest: wanted.lowest.max(LOW_TOP + 1), highest, ..wanted };
        if let Ok(base) = search(above, size, &mut space) {
            return Ok(base);
        }
    }
    search(Requirements { highest: highest.min(LOW_TOP), ..wanted }, size, &mut space)
}

/// VirtualAlloc2(process, address, size, type, protection, parameters,
/// count).
pub fn virtual_alloc2(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let (process, address, size) = (a[0], a[1], a[2]);
    let (kind, protect) = (a[3] as u32, a[4] as u32);
    let top = user_top(ctx, memory);
    let wanted = match parameters(memory, a[5], a[6] as u32, top) {
        Ok(wanted) => wanted,
        Err(code) => return fail(ctx, code),
    };
    // An address of one's own goes with no requirements.
    if address != 0 && wanted.any() {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    }
    // A NULL process is this one.
    let remote = match if process == 0 { Some(true) } else { own_process(ctx, process) } {
        Some(true) => None,
        Some(false) => crate::win32::sync::process_id(ctx, process as u32),
        None => return fail(ctx, ERROR_INVALID_HANDLE),
    };
    if kind & (MEM_RESERVE_PLACEHOLDER | MEM_REPLACE_PLACEHOLDER) != 0 {
        let done = match remote {
            None => placeholder(ctx, memory, address, size, kind, protect, wanted, top),
            Some(_) => Err(ERROR_NOT_SUPPORTED),
        };
        if std::env::var_os("OTW_TRACE_VMEM").is_some() {
            eprintln!("[vmem] VirtualAlloc2 placeholder {address:#x} size {size:#x} type {kind:#x} {wanted:x?} -> {done:x?}");
        }
        return done.unwrap_or_else(|code| fail(ctx, code));
    }
    if !wanted.any() || kind & MEM_RESERVE == 0 {
        // VirtualAlloc(Ex) as it is.
        let (name, args) = match remote {
            None => ("VirtualAlloc", vec![address, size, kind as u64, protect as u64]),
            Some(_) => ("VirtualAllocEx", vec![process, address, size, kind as u64, protect as u64]),
        };
        return allocate(ctx, memory, name, &args);
    }
    if size == 0 {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    }
    // No higher than the process's user space goes.
    let wanted = Requirements { highest: if wanted.highest == 0 { top } else { wanted.highest }, ..wanted };
    let found = match remote {
        None => search(wanted, size, &mut Local { ctx, memory, size, kind, protect }),
        Some(pid) => search(wanted, size, &mut Remote { ctx, memory, pid, size, kind, protect }),
    };
    if std::env::var_os("OTW_TRACE_VMEM").is_some() {
        eprintln!(
            "[vmem] VirtualAlloc2 {size:#x} in [{:#x}, {:#x}] align {:#x}{} -> {found:x?}",
            wanted.lowest,
            wanted.highest,
            wanted.alignment,
            if remote.is_some() { " (another process)" } else { "" }
        );
    }
    match found {
        Ok(base) => base,
        Err(code) => fail(ctx, code),
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::nt6::testing::{last_error, x64};

    /// An address space of used ranges [start, end), the rest free.
    struct Fake {
        used: Vec<(u64, u64)>,
        size: u64,
        tried: Vec<u64>,
    }

    impl Space for Fake {
        fn query(&mut self, address: u64) -> Option<(u64, u64, bool)> {
            if let Some(&(start, end)) = self.used.iter().find(|&&(s, e)| address >= s && address < e) {
                return Some((start, end - start, false));
            }
            let page = address & !0xFFF;
            let next = self.used.iter().map(|&(s, _)| s).filter(|&s| s > address).min().unwrap_or(if address > LOW_TOP { 0x7FFF_FFFF_0000 } else { 0x1_0000_0000 });
            Some((page, next - page, true))
        }
        fn reserve(&mut self, address: u64) -> Result<u64, u32> {
            let end = address + self.size;
            if self.used.iter().any(|&(s, e)| address < e && s < end) {
                return Err(487);
            }
            self.tried.push(address);
            self.used.push((address, end));
            Ok(address)
        }
    }

    fn wanted(lowest: u64, highest: u64, alignment: u64) -> Requirements {
        Requirements { lowest, highest, alignment }
    }

    #[test]
    fn the_first_free_run_in_the_range_that_fits() {
        // Used: 0x1000_0000..0x1002_0000 and 0x1003_0000..0x1010_0000;
        // the gap between is too small for 0x2_0000.
        let mut space = Fake { used: vec![(0x1000_0000, 0x1002_0000), (0x1003_0000, 0x1010_0000)], size: 0x2_0000, tried: vec![] };
        let found = search(wanted(0x1000_0000, 0x1FFF_FFFF, 0), 0x2_0000, &mut space);
        assert_eq!(found, Ok(0x1010_0000));
        assert_eq!(space.tried, [0x1010_0000]);
    }

    #[test]
    fn alignment_and_the_highest_address_are_kept() {
        let mut space = Fake { used: vec![(0x10_0000, 0x10_8000)], size: 0x1_0000, tried: vec![] };
        // 1 MiB alignment: past the used run, the next MiB.
        assert_eq!(search(wanted(0x10_0000, 0x7FFF_FFFF, 0x10_0000), 0x1_0000, &mut space), Ok(0x20_0000));
        // A range with no room: nothing reserved.
        let mut full = Fake { used: vec![(0x10_0000, 0x30_0000)], size: 0x1_0000, tried: vec![] };
        assert_eq!(search(wanted(0x10_0000, 0x2F_FFFF, 0), 0x1_0000, &mut full), Err(ERROR_NOT_ENOUGH_MEMORY));
        assert!(full.tried.is_empty());
        // The region's last byte may be the highest address.
        let mut exact = Fake { used: vec![], size: 0x1_0000, tried: vec![] };
        assert_eq!(search(wanted(0x50_0000, 0x50_FFFF, 0), 0x1_0000, &mut exact), Ok(0x50_0000));
    }

    #[test]
    fn a_range_above_4_gib_starts_where_it_says() {
        let mut space = Fake { used: vec![], size: 0x1_0000, tried: vec![] };
        assert_eq!(search(wanted(0x2_0000_0000, 0, 0), 0x1_0000, &mut space), Ok(0x2_0000_0000));
    }

    #[test]
    fn above_4_gib_a_taken_range_is_stepped_over() {
        // #1995: 4 GiB on 4 GiB (Windows: "align 4g size 4g: ok=1",
        // va1995-windows-x64.txt) where a reservation lies across the
        // first two such addresses.
        const GIB4: u64 = 0x1_0000_0000;
        let mut space = Fake { used: vec![(GIB4 + 0x1000_0000, 2 * GIB4 + 0x1_0000)], size: GIB4, tried: vec![] };
        assert_eq!(search(wanted(0, 0, GIB4), GIB4, &mut space), Ok(3 * GIB4));
        assert_eq!(space.tried, [3 * GIB4]);
        // A smaller alignment: right after it.
        let mut space = Fake { used: vec![(GIB4, GIB4 + 0x2_0000)], size: 0x10_0000, tried: vec![] };
        assert_eq!(search(wanted(GIB4, 0, 0x4_0000), 0x10_0000, &mut space), Ok(GIB4 + 0x4_0000));
    }

    /// MEM_EXTENDED_PARAMETER entries at 0x2000, requirements at 0x3000.
    fn parameter(memory: &mut dyn GuestMemory, index: u32, kind: u64, value: u64) {
        let _ = memory.write_u64(0x2000 + index * 16, kind);
        let _ = memory.write_u64(0x2008 + index * 16, value);
    }

    fn requirements(memory: &mut dyn GuestMemory, lowest: u64, highest: u64, alignment: u64) {
        let _ = memory.write_u64(0x3000, lowest);
        let _ = memory.write_u64(0x3008, highest);
        let _ = memory.write_u64(0x3010, alignment);
        parameter(memory, 0, ADDRESS_REQUIREMENTS, 0x3000);
    }

    #[test]
    fn parameters_are_checked_as_windows_does() {
        let (_, mut memory) = x64();
        requirements(&mut memory, 0x1000_0000, 0x7FFF_FFFF, 0x10_0000);
        assert_eq!(parameters(&mut memory, 0x2000, 1, USER_SPACE_TOP), Ok(wanted(0x1000_0000, 0x7FFF_FFFF, 0x10_0000)));
        // Alignment below 64 KiB or not a power of two.
        requirements(&mut memory, 0, 0, 0x1000);
        assert_eq!(parameters(&mut memory, 0x2000, 1, USER_SPACE_TOP), Err(ERROR_INVALID_PARAMETER));
        requirements(&mut memory, 0, 0, 0x3_0000);
        assert_eq!(parameters(&mut memory, 0x2000, 1, USER_SPACE_TOP), Err(ERROR_INVALID_PARAMETER));
        // The lowest address off the granularity; the highest not a page's
        // last byte, or not above the lowest.
        requirements(&mut memory, 0x1000, 0, 0);
        assert_eq!(parameters(&mut memory, 0x2000, 1, USER_SPACE_TOP), Err(ERROR_INVALID_PARAMETER));
        requirements(&mut memory, 0, 0x8000_0000, 0);
        assert_eq!(parameters(&mut memory, 0x2000, 1, USER_SPACE_TOP), Err(ERROR_INVALID_PARAMETER));
        requirements(&mut memory, 0x2000_0000, 0x1FFF_FFFF, 0);
        assert_eq!(parameters(&mut memory, 0x2000, 1, USER_SPACE_TOP), Err(ERROR_INVALID_PARAMETER));
        // The one NUMA node; a second of the same type; unknown types.
        requirements(&mut memory, 0, 0, 0);
        parameter(&mut memory, 1, NUMA_NODE, 0);
        assert!(parameters(&mut memory, 0x2000, 2, USER_SPACE_TOP).is_ok());
        parameter(&mut memory, 1, NUMA_NODE, 1);
        assert_eq!(parameters(&mut memory, 0x2000, 2, USER_SPACE_TOP), Err(ERROR_INVALID_PARAMETER));
        parameter(&mut memory, 1, ADDRESS_REQUIREMENTS, 0x3000);
        assert_eq!(parameters(&mut memory, 0x2000, 2, USER_SPACE_TOP), Err(ERROR_INVALID_PARAMETER));
        parameter(&mut memory, 1, 0, 0);
        assert_eq!(parameters(&mut memory, 0x2000, 2, USER_SPACE_TOP), Err(ERROR_INVALID_PARAMETER));
        parameter(&mut memory, 1, PARTITION_HANDLE, 0x44);
        assert_eq!(parameters(&mut memory, 0x2000, 2, USER_SPACE_TOP), Err(ERROR_NOT_SUPPORTED));
        // A count with no array.
        assert_eq!(parameters(&mut memory, 0, 1, USER_SPACE_TOP), Err(ERROR_INVALID_PARAMETER));
        assert_eq!(parameters(&mut memory, 0, 0, USER_SPACE_TOP), Ok(wanted(0, 0, 0)));
    }

    #[test]
    fn a_32_bit_process_gives_its_requirements_in_pointers_of_4_bytes() {
        // Issue #116. MEM_EXTENDED_PARAMETER stays 16 bytes (8-aligned);
        // MEM_ADDRESS_REQUIREMENTS is two pointers and a SIZE_T: 12 bytes.
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        parameter(&mut memory, 0, ADDRESS_REQUIREMENTS, 0x3000);
        for (at, value) in [(0x3000, 0x1000_0000u32), (0x3004, 0x1FFF_FFFF), (0x3008, 0x2_0000)] {
            let _ = memory.write_u32(at, value);
        }
        assert_eq!(parameters(&mut memory, 0x2000, 1, SMALL_ADDRESS_TOP), Ok(wanted(0x1000_0000, 0x1FFF_FFFF, 0x2_0000)));
        // Above 2 GiB only for a large-address-aware program.
        let _ = memory.write_u32(0x3004, 0x9FFF_FFFF);
        assert_eq!(parameters(&mut memory, 0x2000, 1, SMALL_ADDRESS_TOP), Err(ERROR_INVALID_PARAMETER));
        assert!(parameters(&mut memory, 0x2000, 1, LARGE_ADDRESS_TOP).is_ok());
    }

    #[test]
    fn a_32_bit_process_s_user_space_is_2_or_4_gib() {
        let mut ctx = ApiContext::default();
        ctx.image_base = 0x40_0000;
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let _ = memory.write_u32(0x40_003C, 0x80);
        assert_eq!(user_top(&ctx, &mut memory), SMALL_ADDRESS_TOP);
        // IMAGE_FILE_LARGE_ADDRESS_AWARE in the file header.
        let _ = memory.write_bytes(0x40_0080 + 22, &0x0122u16.to_le_bytes());
        assert_eq!(user_top(&ctx, &mut memory), LARGE_ADDRESS_TOP);
        let (ctx, mut memory) = x64();
        assert_eq!(user_top(&ctx, &mut memory), USER_SPACE_TOP);
    }

    #[test]
    fn what_virtual_alloc2_refuses() {
        let (ctx, mut memory) = x64();
        // A placeholder that is not PAGE_NOACCESS.
        assert_eq!(virtual_alloc2(&ctx, &mut memory, &[0, 0, 0x1_0000, 0x4_2000, 4, 0, 0]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
        // An address and requirements together.
        requirements(&mut memory, 0x1000_0000, 0, 0);
        assert_eq!(virtual_alloc2(&ctx, &mut memory, &[0, 0x2000_0000, 0x1_0000, 0x2000, 4, 0x2000, 1]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
        // A handle that is no process.
        assert_eq!(virtual_alloc2(&ctx, &mut memory, &[0x1234, 0, 0x1_0000, 0x2000, 4, 0, 0]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_HANDLE);
    }
}
