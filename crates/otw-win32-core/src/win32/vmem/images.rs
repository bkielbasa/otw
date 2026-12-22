//! A loaded image's pages as its sections make them (#1433): what
//! VirtualQuery says of each page of an executable or DLL the loader laid
//! out, and the rights the page tables give the program there
//! (`GuestMemory::set_page_access`, as for a view of a section: #1408).
//!
//! The headers are read-only; each section's pages are read-only, or
//! read-write where its characteristics say IMAGE_SCN_MEM_WRITE (executable
//! or not: whether code may run there is DEP's, `vmem::executable`). A page
//! two sections share (a section alignment under the page size, old
//! linkers' 512 bytes) has the more of their rights: written by either
//! without a fault. The loader gives the rights once it has written the
//! image (relocations, the import address tables, static TLS's index,
//! NTDLL's imports bound at start), before any of the image's code runs;
//! VirtualProtect changes them as it changes what VirtualQuery says. OTW's
//! own writes into an image later (an import bound by OTW, a remote
//! process's WriteProcessMemory, TLS) go through the kernel's or Unicorn's
//! own write path, which the program's rights do not stop.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::PageAccess;
use crate::win32::{ApiContext, GuestMemory};

const PAGE: u32 = 0x1000;
const IMAGE_SCN_MEM_EXECUTE: u32 = 0x2000_0000;
const IMAGE_SCN_MEM_WRITE: u32 = 0x8000_0000;

/// A section of an image: [start, end) as RVAs, its characteristics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Section {
    pub start: u32,
    pub end: u32,
    pub flags: u32,
}

/// The sections of the image laid out at `base`, from its headers (as many
/// as Windows takes, 96); a section of no virtual size is its raw size.
pub fn sections(memory: &mut dyn GuestMemory, base: u32) -> Option<Vec<Section>> {
    let pe = base.checked_add(memory.read_u32(base + 0x3C)?)?;
    let count = memory.read_u32(pe + 4)? >> 16;
    let first = pe + 24 + (memory.read_u32(pe + 20)? & 0xFFFF);
    let mut found = Vec::new();
    for index in 0..count.min(96) {
        let header = first + index * 40;
        let virtual_size = memory.read_u32(header + 8)?;
        let start = memory.read_u32(header + 12)?;
        let size = if virtual_size != 0 { virtual_size } else { memory.read_u32(header + 16)? };
        let flags = memory.read_u32(header + 36)?;
        found.push(Section { start, end: start.saturating_add(size), flags });
    }
    Some(found)
}

/// The protection of the page at `rva` of an image of `sections`: the
/// most of the rights of the sections on it (any part of the page), as
/// PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_READ, PAGE_READWRITE or
/// PAGE_READONLY; the headers and what no section covers PAGE_READONLY.
pub fn page_protection(sections: &[Section], rva: u32) -> u32 {
    let page = rva & !(PAGE - 1);
    let end = page.saturating_add(PAGE);
    let flags = sections.iter().filter(|s| s.start < end && s.end > page).fold(0, |all, s| all | s.flags);
    match (flags & IMAGE_SCN_MEM_EXECUTE != 0, flags & IMAGE_SCN_MEM_WRITE != 0) {
        (true, true) => 0x40,
        (true, false) => 0x20,
        (false, true) => 0x04,
        (false, false) => 0x02,
    }
}

/// What the program may do with a page of protection `protect`: a
/// copy-on-write page is its own to write.
pub fn access_of(protect: u32) -> PageAccess {
    match protect & 0xFF {
        0x01 => PageAccess::NoAccess,
        0x02 | 0x10 | 0x20 => PageAccess::ReadOnly,
        _ => PageAccess::ReadWrite,
    }
}

/// Give the pages of the loaded image at `base` the rights of their
/// protection (its sections', or VirtualProtect's where it changed them),
/// a run of one access at a time. Done by the loader once it has written
/// the image, before its code runs. Nothing for an address that is no
/// loaded module's, or headers that cannot be read.
pub fn give_rights(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u32) {
    let Some(size) = ctx.modules.borrow().iter().find(|m| m.image_base == base).map(|m| m.size) else { return };
    let Some(sections) = sections(memory, base) else { return };
    let count = size.div_ceil(PAGE);
    let access_at = |index: u32| {
        let page = base.wrapping_add(index * PAGE);
        let changed = ctx.shared.borrow().vmem.image_pages.get(&page).copied();
        access_of(changed.unwrap_or_else(|| page_protection(&sections, index * PAGE)))
    };
    let mut index = 0;
    while index < count {
        let access = access_at(index);
        let mut next = index + 1;
        while next < count && access_at(next) == access {
            next += 1;
        }
        memory.set_page_access(u64::from(base) + u64::from(index * PAGE), u64::from((next - index) * PAGE), access);
        index = next;
    }
}

#[cfg(test)]
#[path = "images_tests.rs"]
mod tests;
