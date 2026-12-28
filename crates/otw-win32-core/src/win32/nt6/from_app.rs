//! The mapping and memory functions for apps, KERNELBASE's
//! CreateFileMappingFromApp, OpenFileMappingFromApp, MapViewOfFileFromApp,
//! VirtualAllocFromApp and VirtualProtectFromApp, and CreateFileMapping2
//! (#2260): the functions they are named after with a 64-bit size or
//! offset in one, as Windows did them in `kern2260.c` (section `app`):
//!
//! - MapViewOfFileFromApp refuses a view that is written and executed, and
//!   the access bit 0x80000000: ERROR_INVALID_PARAMETER.
//! - VirtualAllocFromApp gives no executable pages
//!   (ERROR_INVALID_PARAMETER); VirtualProtectFromApp makes them.
//! - CreateFileMapping2's handle has the access asked for, none too. Its
//!   allocation attributes are the SEC_ flags alone. A parameter list
//!   without a count, a count without a list, and a first parameter of a
//!   type sections do not have are ERROR_INVALID_PARAMETER; the ones they
//!   have (a NUMA node, a signing level) are ERROR_NOT_SUPPORTED here.
//!   PAGE_EXECUTE, which it alone takes, is PAGE_EXECUTE_READ here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::fail;
use crate::kernel::{
    pe::ImportName,
    syscall::{Args, SystemCalls},
};
use crate::win32::{sync, ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_PARAMETER: u32 = 87;

const FILE_MAP_WRITE: u32 = 0x2;
const FILE_MAP_EXECUTE: u32 = 0x20;
const NO_ACCESS_BIT: u32 = 0x8000_0000;
const PAGE_EXECUTE: u32 = 0x10;
const PAGE_EXECUTE_READ: u32 = 0x20;
/// PAGE_EXECUTE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE,
/// PAGE_EXECUTE_WRITECOPY.
const PAGE_EXECUTE_ANY: u32 = 0xF0;
const PAGE_GUARD: u32 = 0x100;
const PAGE_WRITECOPY: u64 = 0x08;
const PAGE_EXECUTE_WRITECOPY: u64 = 0x80;
const ERROR_ACCESS_DENIED: u32 = 5;
/// MEM_EXTENDED_PARAMETER's type (its low byte): a physical memory flag,
/// which a section does not have.
const USER_PHYSICAL_FLAGS: u64 = 1;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "OpenFileMappingFromApp" => 3,
        "MapViewOfFileFromApp" | "VirtualAllocFromApp" | "VirtualProtectFromApp" => 4,
        "CreateFileMappingFromApp" => 5,
        "CreateFileMapping2" => 9,
        _ => return None,
    })
}

/// The arguments a 32-bit caller passes in two stack slots (a ULONG64).
pub fn joined(name: &str) -> &'static [usize] {
    match name {
        "MapViewOfFileFromApp" => &[2],
        "CreateFileMappingFromApp" => &[3],
        "CreateFileMapping2" => &[5],
        _ => &[],
    }
}

/// KERNEL32's `name`, as the program's own call goes.
fn plain(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u64 {
    let args = if memory.ptr_size() == 8 {
        Args::new(args.to_vec(), true)
    } else {
        Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>())
    };
    SystemCalls::call(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).map_or(0, |o| o.wide.unwrap_or(u64::from(o.value)))
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let halves = |value: u64| (value >> 32, value & 0xFFFF_FFFF);
    Some(match name {
        // (file, attributes, protection, size, name)
        "CreateFileMappingFromApp" => {
            if !is_section_protection(a[2] as u32) || is_empty(a[0], a[3]) {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let (high, low) = halves(a[3]);
            plain(ctx, memory, "CreateFileMappingW", &[a[0], a[1], a[2], high, low, a[4]])
        }
        "OpenFileMappingFromApp" if a[2] == 0 => fail(ctx, ERROR_INVALID_PARAMETER),
        "OpenFileMappingFromApp" => plain(ctx, memory, "OpenFileMappingW", &a[..3]),
        // (section, access, offset, size)
        "MapViewOfFileFromApp" => {
            let access = a[1] as u32;
            if access & (FILE_MAP_WRITE | FILE_MAP_EXECUTE) == FILE_MAP_WRITE | FILE_MAP_EXECUTE || access & NO_ACCESS_BIT != 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            // (A section of no file: the plain function does not look at
            // its end.)
            if section_size(ctx, a[0] as u32).is_some_and(|size| a[2].checked_add(a[3]).is_none_or(|end| end > size)) {
                return Some(fail(ctx, ERROR_ACCESS_DENIED));
            }
            let (high, low) = halves(a[2]);
            plain(ctx, memory, "MapViewOfFile", &[a[0], a[1], high, low, a[3]])
        }
        "VirtualAllocFromApp" if a[3] as u32 & PAGE_EXECUTE_ANY != 0 || a[3] & 0xFF == PAGE_WRITECOPY => fail(ctx, ERROR_INVALID_PARAMETER),
        "VirtualAllocFromApp" | "VirtualProtectFromApp" if !is_page_protection(a[if name == "VirtualAllocFromApp" { 3 } else { 2 }] as u32) => fail(ctx, ERROR_INVALID_PARAMETER),
        "VirtualAllocFromApp" => plain(ctx, memory, "VirtualAlloc", &a[..4]),
        // (Copy-on-write is for views and images.)
        "VirtualProtectFromApp" if matches!(a[2] & 0xFF, PAGE_WRITECOPY | PAGE_EXECUTE_WRITECOPY) && crate::win32::vmem::is_allocated(ctx, a[0]) => fail(ctx, ERROR_INVALID_PARAMETER),
        "VirtualProtectFromApp" => plain(ctx, memory, "VirtualProtect", &a[..4]),
        _ => create2(ctx, memory, a),
    })
}

/// Whether a section can have the page protection `protection` (its high
/// half: SEC_* attributes). No PAGE_GUARD, and neither PAGE_NOACCESS nor
/// PAGE_EXECUTE.
fn is_section_protection(protection: u32) -> bool {
    protection & PAGE_GUARD == 0 && sync::access::on_create_mapping(protection).is_some()
}

/// Whether pages can have the protection `protection`: one of the eight,
/// with PAGE_GUARD, PAGE_NOCACHE and PAGE_WRITECOMBINE or
/// PAGE_TARGETS_INVALID, and no section's attribute.
fn is_page_protection(protection: u32) -> bool {
    (protection & 0xFF).is_power_of_two() && protection & !(0x4000_07FF) == 0
}

/// How much memory the section `handle` has, if it is of no file.
fn section_size(ctx: &ApiContext, handle: u32) -> Option<u64> {
    use crate::win32::kobj::{self, Object};
    let pid = ctx.shared.borrow().pid;
    kobj::with(|k| match k.get(pid, handle) {
        Some(Object::Section { size, .. } | Object::ReservedSection { size, .. }) => Some(*size),
        _ => None,
    })
}

/// Whether a section would be of no size: one of no file, of 0 bytes.
fn is_empty(file: u64, size: u64) -> bool {
    file as u32 == u32::MAX && size == 0
}

/// CreateFileMapping2(file, attributes, access, protection, allocation
/// attributes, size, name, parameters, their count).
fn create2(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let (access, protection, attributes) = (a[2] as u32, a[3] as u32, a[4] as u32);
    let (parameters, count) = (a[7], a[8] as u32);
    if attributes & 0xFFFF != 0 || protection & !0xFFFF != 0 || (parameters == 0) != (count == 0) {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    }
    if count != 0 {
        let first = memory.read_u64_at(parameters).unwrap_or(USER_PHYSICAL_FLAGS) & 0xFF;
        return fail(ctx, if first == 0 || first == USER_PHYSICAL_FLAGS { ERROR_INVALID_PARAMETER } else { ERROR_NOT_SUPPORTED });
    }
    let protection = if protection == PAGE_EXECUTE { PAGE_EXECUTE_READ } else { protection };
    if !is_section_protection(protection) || is_empty(a[0], a[5]) {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    }
    let (high, low) = (a[5] >> 32, a[5] & 0xFFFF_FFFF);
    let section = plain(ctx, memory, "CreateFileMappingW", &[a[0], a[1], u64::from(protection | attributes), high, low, a[6]]);
    if section != 0 {
        use sync::access::{on_open, set_of, Kind};
        set_of(ctx, Kind::Section, section as u32, on_open(Kind::Section, access).unwrap_or(0));
    }
    section
}

#[cfg(test)]
#[path = "from_app_tests.rs"]
mod tests;
