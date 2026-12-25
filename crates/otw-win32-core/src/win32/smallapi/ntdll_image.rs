//! NTDLL's image header helpers and RtlLengthRequiredSid (#2229), as
//! Windows answered `conf2229.c` (testdata/conf2229-windows-x64.txt):
//!
//! - RtlImageNtHeader(base): base + e_lfanew when the image starts with
//!   "MZ" and the NT headers with "PE\0\0"; NULL otherwise (NULL too).
//! - RtlImageDirectoryEntryToData(base, as image, entry, &size): a
//!   directory's data (the RVA's address in a mapped image; in a file
//!   read as it is, the section's raw data) and its size; an entry past
//!   the image's count or one the image does not have is NULL with the
//!   size untouched. A base with its low bits set (LoadLibraryEx's data
//!   file handle) is the image at the base without them (x64's answer).
//! - RtlLengthRequiredSid(count): 8 + 4 for each sub-authority.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "RtlImageNtHeader" | "RtlLengthRequiredSid" => 1,
        "RtlImageDirectoryEntryToData" => 4,
        _ => return None,
    })
}

/// Where the NT headers of the image at `base` are, if it has them.
pub fn nt_headers(memory: &mut dyn GuestMemory, base: u64) -> Option<u64> {
    if base == 0 || memory.read_u16_at(base)? != 0x5A4D {
        return None;
    }
    let at = base + u64::from(memory.read_u32_at(base + 0x3C)?);
    (memory.read_u32_at(at)? == 0x0000_4550).then_some(at)
}

/// The address of directory `entry`'s data and its size.
pub fn directory(memory: &mut dyn GuestMemory, base: u64, image: bool, entry: u32) -> Option<(u64, u32)> {
    let nt = nt_headers(memory, base)?;
    let optional = nt + 24;
    let wide = memory.read_u16_at(optional)? == 0x20B;
    let (count_at, table) = if wide { (optional + 108, optional + 112) } else { (optional + 92, optional + 96) };
    if entry >= memory.read_u32_at(count_at)? {
        return None;
    }
    let rva = memory.read_u32_at(table + 8 * u64::from(entry))?;
    let size = memory.read_u32_at(table + 8 * u64::from(entry) + 4)?;
    if rva == 0 {
        return None;
    }
    if image {
        return Some((base + u64::from(rva), size));
    }
    let sections = memory.read_u16_at(nt + 6)?;
    let first = optional + u64::from(memory.read_u16_at(nt + 20)?);
    for index in 0..u64::from(sections) {
        let header = first + 40 * index;
        let (virtual_size, address) = (memory.read_u32_at(header + 8)?, memory.read_u32_at(header + 12)?);
        let (raw_size, raw) = (memory.read_u32_at(header + 16)?, memory.read_u32_at(header + 20)?);
        if rva >= address && rva < address + virtual_size.max(raw_size) {
            return Some((base + u64::from(rva - address + raw), size));
        }
    }
    // In the headers: where it is in the file too.
    Some((base + u64::from(rva), size))
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let whole = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let give_back = |value: u64| crate::win32::x64::give_back(ctx, value);
    Some(match name {
        "RtlImageNtHeader" => nt_headers(memory, whole(0)).map_or(0, give_back),
        "RtlImageDirectoryEntryToData" => {
            let base = whole(0) & !3;
            match directory(memory, base, args[1] as u8 != 0, args[2] & 0xFFFF) {
                Some((at, size)) => {
                    if whole(3) != 0 {
                        let _ = memory.write_u32_at(whole(3), size);
                    }
                    give_back(at)
                }
                None => 0,
            }
        }
        "RtlLengthRequiredSid" => 8u32.wrapping_add(args[0].wrapping_mul(4)),
        _ => return None,
    })
}

#[cfg(test)]
#[path = "ntdll_image_tests.rs"]
mod tests;
