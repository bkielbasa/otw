//! NtMapViewOfSectionEx, and the allocation type and extended parameters
//! it and MapViewOfFile3 take (#2406).
//!
//! NtMapViewOfSectionEx(section, process, &base, &offset, &size,
//! allocation type, protection, extended parameters, their count) is
//! NtMapViewOfSection without the zero bits, the commit size and the
//! inherit disposition, and answers as it does. What it adds, as
//! measured on Windows Server 2025 and 2022
//! (`scripts/windows-oracle/xmap2406.c`,
//! `testdata/xmap2406-windows.txt`), each refusal
//! STATUS_INVALID_PARAMETER (ERROR_INVALID_PARAMETER from
//! MapViewOfFile3):
//!
//! - the allocation type is 0 or MEM_TOP_DOWN, or
//!   MEM_REPLACE_PLACEHOLDER at an address (`vmem::placeholders`, #2801);
//!   MEM_RESERVE, MEM_COMMIT, MEM_LARGE_PAGES, 1 and
//!   MEM_REPLACE_PLACEHOLDER at no address are refused;
//! - parameters with a count of 0, a count with no parameters, a
//!   parameter of type 0 or of no known type, and a type given twice are
//!   refused;
//! - MemExtendedParameterAddressRequirements places the view between its
//!   lowest and highest address: all three fields 0 ask nothing; the
//!   lowest is on 64 KiB, the highest a page's last byte, above the
//!   lowest and no higher than the process's user space (0x7FFFFFFF is
//!   refused in a 32-bit process); any alignment, 64 KiB too, is
//!   refused, and so are requirements together with a base address or
//!   with a NUMA node.
//!
//! The other parameter types (#2421, `scripts/windows-oracle/datafile2420.c`,
//! `testdata/xviewex2421-windows.txt`):
//!
//! - a NUMA node: node 0 asks nothing; any other (the measured machine
//!   has one node, as OTW) is refused;
//! - a partition handle and a user physical handle are refused, whatever
//!   the value;
//! - attribute flags: 0 asks nothing, any flag is refused;
//!   MapViewOfFile3 refuses the parameter itself;
//! - an image machine: 0 asks nothing; any other is refused for a
//!   section that is no image, and for an image it is the image's own
//!   machine or STATUS_NOT_SUPPORTED; MapViewOfFile3 refuses the
//!   parameter itself;
//! - a type whose reserved bits (above the low byte) are set is refused.
//!
//! OTW's views are below 4 GiB, so a range above it has no room.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::nt6::alloc2::{search, user_top, Requirements, Space};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const ERROR_INVALID_PARAMETER: u32 = 87;
use crate::win32::vmem::placeholders::MEM_REPLACE_PLACEHOLDER;
const MEM_TOP_DOWN: u32 = 0x10_0000;
const MEM_FREE: u32 = 0x1_0000;
const STATUS_NOT_SUPPORTED: u32 = 0xC000_00BB;
const GRANULARITY: u64 = 0x1_0000;
/// MemExtendedParameterAddressRequirements, …NumaNode, …AttributeFlags
/// and the last type there is, …ImageMachine.
const ADDRESS_REQUIREMENTS: u64 = 1;
const NUMA_NODE: u64 = 2;
const ATTRIBUTE_FLAGS: u64 = 5;
const IMAGE_MACHINE: u64 = 6;
const LAST_TYPE: u64 = IMAGE_MACHINE;

/// Where the allocation type and the `count` extended parameters at
/// `parameters` let a view go, `base` the address asked for: None
/// anywhere (or at `base`), else the lowest and highest address. Err for
/// what Windows refuses.
pub fn asked(ctx: &ApiContext, memory: &mut dyn GuestMemory, allocation_type: u32, parameters: u64, count: u32, base: u64, win32: bool) -> Result<(Option<Requirements>, u64), ()> {
    // (A placeholder is replaced where it is: at an address.)
    let known = if base != 0 { MEM_TOP_DOWN | MEM_REPLACE_PLACEHOLDER } else { MEM_TOP_DOWN };
    if allocation_type & !known != 0 || (parameters == 0) != (count == 0) || count > 64 {
        return Err(());
    }
    let top = user_top(ctx, memory);
    let (mut found, mut seen, mut machine) = (None, 0u32, 0u64);
    for index in 0..u64::from(count) {
        // (The type is the low byte; the rest is reserved, and 0.)
        let kind = memory.read_u64_at(parameters + index * 16).ok_or(())?;
        let value = memory.read_u64_at(parameters + index * 16 + 8).ok_or(())?;
        if kind == 0 || kind > LAST_TYPE || seen & (1 << kind) != 0 {
            return Err(());
        }
        seen |= 1 << kind;
        match kind {
            ADDRESS_REQUIREMENTS => {}
            // The one node there is.
            NUMA_NODE if value == 0 => continue,
            ATTRIBUTE_FLAGS if value == 0 && !win32 => continue,
            IMAGE_MACHINE if !win32 => {
                machine = value;
                continue;
            }
            // A partition, a user physical handle, any attribute flag,
            // and for MapViewOfFile3 attribute flags and a machine at all.
            _ => return Err(()),
        }
        // MEM_ADDRESS_REQUIREMENTS: two pointers and a SIZE_T.
        let width = u64::from(memory.ptr_size());
        let pointer = if width == 8 { value } else { u64::from(value as u32) };
        let mut field = |index: u64| memory.read_ptr_at(pointer + index * width).ok_or(());
        let (lowest, highest, alignment) = (field(0)?, field(1)?, field(2)?);
        if alignment != 0 {
            return Err(());
        }
        if lowest % GRANULARITY != 0 || lowest > top {
            return Err(());
        }
        if highest != 0 && (highest > top || highest <= lowest || (highest + 1) % 0x1000 != 0) {
            return Err(());
        }
        found = Some(Requirements { lowest, highest, alignment: 0 }).filter(|wanted| wanted.lowest != 0 || wanted.highest != 0);
    }
    // Requirements go with no address of the caller's own, and (as
    // measured with a NUMA node) with no other parameter.
    if found.is_some() && (base != 0 || seen.count_ones() > 1) {
        return Err(());
    }
    Ok((found, machine))
}

/// What a view of `section` asked with MemExtendedParameterImageMachine
/// `machine` (not 0) is refused with, if it is: a section that is no
/// image has no machine to ask for, and an image is mapped as its own
/// machine's only.
fn machine_refused(ctx: &ApiContext, section: u32, machine: u64) -> Option<u32> {
    match crate::win32::image_base::machine(ctx, section) {
        None => Some(STATUS_INVALID_PARAMETER),
        Some(own) if u64::from(own) != machine => Some(STATUS_NOT_SUPPORTED),
        Some(_) => None,
    }
}

/// A process's address space as a view is looked a place for in it: a
/// free run is taken by mapping the view there.
struct Views<'a> {
    ctx: &'a ApiContext,
    memory: &'a mut dyn GuestMemory,
    section: u32,
    target: Option<u32>,
    protect: u32,
    offset: u64,
    size: u64,
    mapped: Option<(u64, u64)>,
}

impl Space for Views<'_> {
    fn query(&mut self, address: u64) -> Option<(u64, u64, bool)> {
        use crate::win32::remote::{ask, Reply, Request};
        let Some(pid) = self.target else {
            if address >> 32 != 0 {
                return None;
            }
            let values = crate::win32::vmem::query(self.ctx, self.memory, address as u32);
            return Some((u64::from(values[0]), u64::from(values[3]), values[4] == MEM_FREE));
        };
        match ask(self.ctx, self.memory, pid, Request::Query { address })? {
            // MEMORY_BASIC_INFORMATION of a 64- or 32-bit process.
            Reply::Bytes(b) if b.len() >= 48 => {
                let at = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap_or_default());
                Some((at(0), at(24), u32::from_le_bytes(b[32..36].try_into().unwrap_or_default()) == MEM_FREE))
            }
            Reply::Bytes(b) if b.len() >= 20 => {
                let at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap_or_default());
                Some((u64::from(at(0)), u64::from(at(12)), at(16) == MEM_FREE))
            }
            _ => None,
        }
    }

    fn reserve(&mut self, address: u64) -> Result<u64, u32> {
        let mapped = match self.target {
            None => crate::win32::ntfile::map_here(self.ctx, self.memory, self.section, self.protect, self.offset, self.size, address),
            Some(pid) => crate::win32::remote::map_view(self.ctx, self.memory, self.section, pid, self.protect, self.offset, self.size, address),
        }?;
        self.mapped = Some(mapped);
        Ok(mapped.0)
    }
}

/// Map a view of this process's `section` here or in process `target`,
/// at the lowest address `within` allows where it fits: (its address,
/// its size), or the Win32 error (ERROR_NOT_ENOUGH_MEMORY where there is
/// no room).
#[allow(clippy::too_many_arguments)]
pub fn map_within(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    section: u32,
    target: Option<u32>,
    protect: u32,
    offset: u64,
    size: u64,
    within: Requirements,
) -> Result<(u64, u64), u32> {
    // (A view of the rest of the section is as long as the rest.)
    let rest = crate::win32::ipc::mapping_of(ctx, section).map_or(0, |(total, _)| total.saturating_sub(offset));
    let room = if size != 0 { size } else { rest };
    // (OTW's views are below 4 GiB.)
    let highest = if within.highest == 0 { u64::from(u32::MAX) } else { within.highest.min(u64::from(u32::MAX)) };
    let mut space = Views { ctx, memory, section, target, protect, offset, size, mapped: None };
    search(Requirements { highest, ..within }, room, &mut space)?;
    space.mapped.ok_or(8)
}

/// NtMapViewOfSection (section, process, &base, zero bits, commit size,
/// &offset, &size, inherit, allocation type, protection) and, `ex`,
/// NtMapViewOfSectionEx (section, process, &base, &offset, &size,
/// allocation type, protection, extended parameters, their count): the
/// status. A view in this process (a sandbox's target maps its IPC
/// memory so) or in another (Firefox's launcher shares its trampolines
/// with the browser process it starts so, #208).
pub fn nt_map(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64], ex: bool) -> u32 {
    use crate::win32::xview;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let (section, base_at) = (arg(0) as u32, arg(2));
    let (offset_at, size_at, protect) = if ex { (arg(3), arg(4), arg(6) as u32) } else { (arg(5), arg(6), arg(9) as u32) };
    // (The process handle needs PROCESS_VM_OPERATION; what is no
    // process, no section, no protection or past the section's end is
    // refused as on Windows: `xview`, #2349.)
    let target = match xview::target(ctx, arg(1) as u32, true) {
        Ok(target) => target,
        Err(status) => return status,
    };
    // (The base, offset and size outs whole, #1960.)
    let offset = if offset_at != 0 { memory.read_u64_at(offset_at).unwrap_or(0) } else { 0 };
    let size = if size_at != 0 { memory.read_ptr_at(size_at).unwrap_or(0) } else { 0 };
    if let Some(status) = xview::refused(ctx, section, protect, offset, size) {
        return status;
    }
    // A view the handle has not the rights for, or the section's
    // protection does not allow (#1368: `sync::access`).
    if let Err(status) = crate::win32::sync::access::check_view(ctx, section, protect) {
        return status;
    }
    let wanted = memory.read_ptr_at(base_at).unwrap_or(0);
    let within = if ex {
        match asked(ctx, memory, arg(5) as u32, arg(7), arg(8) as u32, wanted, false) {
            Ok((within, 0)) => within,
            Ok((within, machine)) => match machine_refused(ctx, section, machine) {
                Some(status) => return status,
                None => within,
            },
            Err(()) => return STATUS_INVALID_PARAMETER,
        }
    } else {
        None
    };
    let mapped = match (within, target) {
        _ if ex && arg(5) as u32 & MEM_REPLACE_PLACEHOLDER != 0 => replace(ctx, memory, section, target, protect, offset, size, wanted).map(|view| (view, size)),
        (Some(within), _) => map_within(ctx, memory, section, target, protect, offset, size, within),
        (None, None) => crate::win32::ntfile::map_here(ctx, memory, section, protect, offset, size, wanted),
        (None, Some(pid)) => crate::win32::remote::map_view(ctx, memory, section, pid, protect, offset, size, wanted),
    };
    match mapped {
        Ok((view, length)) => {
            let _ = memory.write_ptr_at(base_at, view);
            if size_at != 0 {
                // The view's size, in whole pages (the rest of the section for 0).
                let _ = memory.write_ptr_at(size_at, length);
            }
            // (An image not at its base says so.)
            xview::mapped_status(ctx, section, view)
        }
        Err(error) => crate::win32::ntfile::status_of(error),
    }
}

/// A view where a placeholder of this process's is (#2801); another
/// process's are not known here.
#[allow(clippy::too_many_arguments)]
fn replace(ctx: &ApiContext, memory: &mut dyn GuestMemory, section: u32, target: Option<u32>, protect: u32, offset: u64, size: u64, base: u64) -> Result<u64, u32> {
    let mapped = match target {
        None => crate::win32::vmem::placeholders::map_view(ctx, memory, section, protect, offset, size, base),
        Some(_) => Err(ERROR_INVALID_PARAMETER),
    };
    if std::env::var_os("OTW_TRACE_VMEM").is_some() {
        eprintln!("[vmem] view of {section:#x} at {offset:#x} for the placeholder {base:#x} size {size:#x} protection {protect:#x} -> {mapped:x?}");
    }
    mapped
}

/// MapViewOfFile3 (section, process, base, offset, size, allocation
/// type, protection, extended parameters, their count): the view's
/// address, or the last error.
pub fn map3(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> Result<u64, u32> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let within = asked(ctx, memory, arg(5) as u32, arg(7), arg(8) as u32, arg(2), true).map(|(within, _)| within);
    if within.is_ok() && arg(5) as u32 & MEM_REPLACE_PLACEHOLDER != 0 {
        use crate::win32::xview;
        let (section, protect, offset, size) = (arg(0) as u32, arg(6) as u32, arg(3), arg(4));
        let target = if arg(1) == 0 { None } else { xview::target(ctx, arg(1) as u32, true).map_err(xview::win32_error)? };
        if let Some(status) = xview::refused(ctx, section, protect, offset, size) {
            return Err(xview::win32_error(status));
        }
        crate::win32::sync::access::check_view(ctx, section, protect).map_err(crate::win32::sync::access::view_error)?;
        return replace(ctx, memory, section, target, protect, offset, size, arg(2));
    }
    crate::win32::xview::map_win32(ctx, memory, arg(0) as u32, arg(1) as u32, true, arg(6) as u32, arg(3), arg(4), arg(2), within.map_err(|()| ERROR_INVALID_PARAMETER))
}

// (Tested with `xview`'s processes: `xmap2406_ex_tests.rs`.)
