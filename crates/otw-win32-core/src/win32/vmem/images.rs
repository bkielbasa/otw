//! A loaded image's pages as its sections make them (#1433): what
//! VirtualQuery says of each page of an executable or DLL the loader laid
//! out, and the rights the page tables give the program there
//! (`GuestMemory::set_page_access`, as for a view of a section: #1408).
//!
//! The headers are read-only; each section's pages are read-only, or
//! read-write where its characteristics say IMAGE_SCN_MEM_WRITE (executable
//! or not: whether code may run there is DEP's, `vmem::executable`).
//! VirtualQuery says what Windows says (#1448, `img1448.c`): a writable
//! page is PAGE_WRITECOPY (PAGE_EXECUTE_WRITECOPY) until written, then
//! PAGE_READWRITE (PAGE_EXECUTE_READWRITE), a region of its own; the
//! loader's writes (the import address table, NTDLL's relocations of an
//! image that is not dynamic-base) count; VirtualProtect keeps a writable
//! protection as copy-on-write and answers the old one VirtualQuery said. A
//! page
//! two sections share (a section alignment under the page size, old
//! linkers' 512 bytes) has the more of their rights: written by either
//! without a fault. The loader gives the rights once it has written the
//! image (relocations, the import address tables, static TLS's index,
//! NTDLL's imports bound at start), before any of the image's code runs;
//! VirtualProtect changes them as it changes what VirtualQuery says. OTW's
//! own writes into an image later (an import bound by OTW, a remote
//! process's WriteProcessMemory, TLS) go through the kernel's or Unicorn's
//! own write path, which the program's rights do not stop.
//!
//! A 64-bit program linked above 4 GiB without relocations runs at that
//! base, and the same pages are the image at the base cut to 32 bits,
//! where the subsystem knows it (#129). The rights are given at both
//! addresses; DEP, VirtualProtect and VirtualQuery take an address in the
//! high view as the same place in the low one (#1449: `image_at`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeSet;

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
/// PAGE_EXECUTE_WRITECOPY, PAGE_EXECUTE_READ, PAGE_WRITECOPY or
/// PAGE_READONLY; the headers and what no section covers PAGE_READONLY.
/// (A written copy-on-write page is said to be PAGE_READWRITE: `seen`.)
pub fn page_protection(sections: &[Section], rva: u32) -> u32 {
    let page = rva & !(PAGE - 1);
    let end = page.saturating_add(PAGE);
    let flags = sections.iter().filter(|s| s.start < end && s.end > page).fold(0, |all, s| all | s.flags);
    match (flags & IMAGE_SCN_MEM_EXECUTE != 0, flags & IMAGE_SCN_MEM_WRITE != 0) {
        (true, true) => 0x80,
        (true, false) => 0x20,
        (false, true) => 0x08,
        (false, false) => 0x02,
    }
}

/// A protection as a page of an image keeps it: a writable one
/// copy-on-write (PAGE_READWRITE asked, PAGE_WRITECOPY kept; PAGE_GUARD
/// and the like stay).
pub fn copy_on_write(protect: u32) -> u32 {
    match protect & 0xFF {
        0x04 => protect & !0xFF | 0x08,
        0x40 => protect & !0xFF | 0x80,
        _ => protect,
    }
}

fn is_copy_on_write(protect: u32) -> bool {
    matches!(protect & 0xFF, 0x08 | 0x80)
}

/// What VirtualQuery says of the image page at `page`, kept as `kept`: a
/// copy-on-write page once written is PAGE_READWRITE
/// (PAGE_EXECUTE_READWRITE), as on Windows, where it is then the
/// process's own copy.
pub fn seen(ctx: &ApiContext, memory: &mut dyn GuestMemory, page: u32, kept: u32) -> u32 {
    if !is_copy_on_write(kept) || !written(ctx, memory, page) {
        return kept;
    }
    kept & !0xFF | if kept & 0xFF == 0x80 { 0x40 } else { 0x04 }
}

fn page_hash(memory: &mut dyn GuestMemory, page: u32) -> Option<u64> {
    memory.read_bytes(page, PAGE as usize).map(|bytes| crate::win32::mapped_file::hash(&bytes))
}

/// Whether the image page at `page` was written since it was laid out:
/// the loader wrote it (`note_loaded`), or its bytes differ from its hash
/// taken when it became copy-on-write. Told by the bytes, as views tell
/// theirs (`views`), so OTW's write path stays as it is: no fault or check
/// per write. Once written it stays so, as Windows' private copy does;
/// a page written with the bytes it had is not told apart.
pub fn written(ctx: &ApiContext, memory: &mut dyn GuestMemory, page: u32) -> bool {
    let recorded = {
        let shared = ctx.shared.borrow();
        if shared.vmem.image_written.contains(&page) {
            return true;
        }
        shared.vmem.image_hashes.get(&page).copied()
    };
    let Some(recorded) = recorded else { return false };
    if page_hash(memory, page).is_none_or(|now| now == recorded) {
        return false;
    }
    let mut shared = ctx.shared.borrow_mut();
    shared.vmem.image_hashes.remove(&page);
    shared.vmem.image_written.insert(page);
    true
}

/// The image page at `page` is made `kept` (VirtualProtect): one made
/// copy-on-write and not written yet is told written from what it holds
/// now.
pub fn note_writable(ctx: &ApiContext, memory: &mut dyn GuestMemory, page: u32, kept: u32) {
    if !is_copy_on_write(kept) || written(ctx, memory, page) || ctx.shared.borrow().vmem.image_hashes.contains_key(&page) {
        return;
    }
    if let Some(hash) = page_hash(memory, page) {
        ctx.shared.borrow_mut().vmem.image_hashes.insert(page, hash);
    }
}

/// What VirtualQuery says of the page at `page` of the image at `base`
/// (`size` bytes), and how many bytes from it say the same: the region.
pub fn run(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u32, size: u32, page: u32) -> Option<(u32, u32)> {
    let sections = sections(memory, base)?;
    let end = base.saturating_add(size.next_multiple_of(PAGE));
    let at = |memory: &mut dyn GuestMemory, page: u32| {
        let changed = ctx.shared.borrow().vmem.image_pages.get(&page).copied();
        let kept = changed.unwrap_or_else(|| page_protection(&sections, page - base));
        seen(ctx, memory, page, kept)
    };
    let protect = at(memory, page);
    let mut next = page + PAGE;
    while next < end && at(memory, next) == protect {
        next += PAGE;
    }
    Some((protect, next - page))
}

const DYNAMIC_BASE: u32 = 0x40;

/// The pages (addresses) of the image at `base`, `size` bytes, the loader
/// wrote, as Windows' loader writes them (img1448.c): the import address
/// table's (data directory 12); and, for an image away from the base its
/// header names that is not IMAGE_DLLCHARACTERISTICS_DYNAMIC_BASE (NTDLL
/// relocates it, where Windows relocates a dynamic-base image as it maps
/// it, leaving it shared), each page a base relocation changes.
pub fn loader_written(memory: &mut dyn GuestMemory, base: u32, size: u32) -> BTreeSet<u32> {
    let mut pages = BTreeSet::new();
    (|| {
        let optional = base.checked_add(memory.read_u32(base + 0x3C)?)?.checked_add(24)?;
        let x64 = memory.read_u32(optional)? & 0xFFFF == 0x20B;
        let (header_base, directories) =
            if x64 { (memory.read_u64(optional + 24)?, optional + 112) } else { (u64::from(memory.read_u32(optional + 28)?), optional + 96) };
        let count = memory.read_u32(directories - 4)?;
        let mut directory = |index: u32| -> Option<(u32, u32)> {
            if index >= count {
                return Some((0, 0));
            }
            Some((memory.read_u32(directories + index * 8)?, memory.read_u32(directories + index * 8 + 4)?))
        };
        let (iat, iat_size) = directory(12)?;
        let (relocations, relocations_size) = directory(5)?;
        let mut add = |from: u32, to: u32| {
            let mut page = from & !(PAGE - 1);
            while page < to && page < size {
                pages.insert(base + page);
                page += PAGE;
            }
        };
        if iat_size != 0 {
            add(iat, iat.saturating_add(iat_size));
        }
        let characteristics = memory.read_u32(optional + 68)? >> 16;
        if header_base == u64::from(base) || characteristics & DYNAMIC_BASE != 0 || relocations_size == 0 {
            return Some(());
        }
        let table = memory.read_bytes(base.checked_add(relocations)?, relocations_size as usize)?;
        let mut at = 0;
        while at + 8 <= table.len() {
            let page = u32::from_le_bytes(table[at..at + 4].try_into().ok()?);
            let length = (u32::from_le_bytes(table[at + 4..at + 8].try_into().ok()?) as usize).min(table.len() - at);
            if length < 8 {
                break;
            }
            for entry in table[at + 8..at + length].chunks_exact(2) {
                let entry = u16::from_le_bytes([entry[0], entry[1]]);
                // ABSOLUTE (0) is padding; HIGHLOW 4 bytes, DIR64 8.
                let width = match entry >> 12 {
                    0 => continue,
                    10 => 8,
                    _ => 4,
                };
                let fixup = page.wrapping_add(u32::from(entry & 0xFFF));
                add(fixup, fixup.saturating_add(width));
            }
            at += length;
        }
        Some(())
    })();
    pages
}

/// The image at `base` is laid out, relocated and bound (before its code
/// runs): what was noted of pages there before (an image unloaded) goes;
/// the pages the loader wrote are written; each copy-on-write page's hash
/// is taken, to tell later whether it was written (#1448).
pub fn note_loaded(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u32) {
    let Some(size) = ctx.modules.borrow().iter().find(|m| m.image_base == base).map(|m| m.size) else { return };
    let Some(sections) = sections(memory, base) else { return };
    let end = base.saturating_add(size.next_multiple_of(PAGE));
    {
        let mut shared = ctx.shared.borrow_mut();
        let state = &mut shared.vmem;
        state.image_pages.retain(|&page, _| page < base || page >= end);
        state.image_hashes.retain(|&page, _| page < base || page >= end);
        state.image_written.retain(|&page| page < base || page >= end);
    }
    let written = loader_written(memory, base, size);
    let mut hashes = Vec::new();
    for page in (base..end).step_by(PAGE as usize) {
        if !written.contains(&page) && is_copy_on_write(page_protection(&sections, page - base)) {
            if let Some(hash) = page_hash(memory, page) {
                hashes.push((page, hash));
            }
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    shared.vmem.image_written.extend(written);
    shared.vmem.image_hashes.extend(hashes);
}

/// The image of `size` bytes at `base` was unloaded: nothing is known of
/// pages there.
pub fn note_unloaded(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u32, size: u32) {
    let end = base.saturating_add(size.next_multiple_of(PAGE));
    super::guard::forget(ctx, memory, u64::from(base), u64::from(end));
    let mut shared = ctx.shared.borrow_mut();
    let state = &mut shared.vmem;
    state.image_pages.retain(|&page, _| page < base || page >= end);
    state.image_hashes.retain(|&page, _| page < base || page >= end);
    state.image_written.retain(|&page| page < base || page >= end);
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

const IMAGE_FILE_DLL: u32 = 0x2000;

/// The base above 4 GiB the image laid out at `base` runs at as well: a
/// 64-bit program linked there without relocations, mapped at its
/// preferred base and at a low one, where the subsystem knows it (#129,
/// `PeImage::high_base`): the same pages at both addresses, whose low
/// halves may differ (#2652, `link_base::low_view`). Told by its header,
/// which keeps the base it was linked for. None for every other image.
pub fn high_base(memory: &mut dyn GuestMemory, base: u32) -> Option<u64> {
    let pe = base.checked_add(memory.read_u32(base.checked_add(0x3C)?)?)?;
    let field = |offset: u32| pe.checked_add(offset);
    // (Characteristics: the high half of the word at +20.)
    if memory.read_u32(field(20)?)? >> 16 & IMAGE_FILE_DLL != 0 || memory.read_u32(field(24)?)? & 0xFFFF != 0x20B {
        return None;
    }
    let linked = memory.read_u64(field(24 + 24)?)?;
    if linked <= u64::from(u32::MAX) {
        return None;
    }
    let machine = (memory.read_u32(field(4)?)? & 0xFFFF) as u16;
    let size = memory.read_u32(field(24 + 56)?)?;
    (crate::kernel::link_base::low_view(machine, false, linked, size) == Some(base)).then_some(linked)
}

/// The other way: the low view's base of the program that runs at `high`,
/// for who has its public base alone; one below 4 GiB as it is. None: no
/// program is there.
pub fn low_base(memory: &mut dyn GuestMemory, high: u64) -> Option<u32> {
    if let Ok(base) = u32::try_from(high) {
        return Some(base);
    }
    let views = crate::kernel::link_base::low_views(high);
    views.into_iter().find(|&base| high_base(memory, base) == Some(high))
}

// ── The base the program sees (#1470) ────────────────────────────────────
//
// Inside the subsystem a module is where it knows it (`image_base`, 32
// bits: the low view of a program mapped twice). What the program is told
// (GetModuleHandle, LoadLibrary, the PEB's ImageBaseAddress, toolhelp and
// EnumProcessModules, RtlPcToFileHeader, RtlLookupFunctionEntry and the
// DISPATCHER_CONTEXT, GetProcAddress and resources in it) is where it runs,
// as on Windows: `public_base` and `public_address` on the way out. What
// it gives back (an HMODULE, an address in its image) may be either view:
// `internal_address` on the way in (the 64-bit calls' narrowing to 32 bits
// gives the same only where the two views' low halves are the same;
// `x64::image_args` has the calls).

/// The base the program is told for the module the subsystem knows at
/// `base`: its high base for a program mapped twice (`high_base`), `base`
/// for every other one.
pub fn public_base(memory: &mut dyn GuestMemory, base: u32) -> u64 {
    high_base(memory, base).unwrap_or(u64::from(base))
}

/// An address `va` as the program sees it: the same place in the high
/// view for an address in a program mapped twice (`high_base`), `va` for
/// any other address.
pub fn public_address(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u32) -> u64 {
    let base = ctx.modules.try_borrow().ok().and_then(|modules| {
        modules.iter().find(|m| va >= m.image_base && va - m.image_base < m.size).map(|m| m.image_base)
    });
    match base.and_then(|base| Some((base, high_base(memory, base)?))) {
        Some((base, high)) => high + u64::from(va - base),
        None => u64::from(va),
    }
}

/// Name the program's image in its PEB (ImageBaseAddress), where it runs
/// (`public_base`): a broker reads it there. Done as the process starts.
pub fn name_in_peb(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let teb = memory.current_tib();
    if memory.ptr_size() == 8 {
        if let Some(peb) = memory.read_u64(teb + 0x60).filter(|&p| p != 0 && p >> 32 == 0) {
            let base = public_base(memory, ctx.image_base);
            let _ = memory.write_u64(peb as u32 + 0x10, base);
        }
    } else if let Some(peb) = memory.read_u32(teb + 0x30).filter(|&p| p != 0 && ctx.shared.borrow().needs_nt) {
        // ImageBaseAddress at 8 in a 32-bit NT program's PEB: Firefox's
        // launcher and sandbox broker read it in their child and check
        // `MZ` there (#194). (Win95's KERNEL32 does not look there.)
        let _ = memory.write_u32(peb + 8, ctx.image_base);
    }
}

/// A module base or an address in a module the program gives, at either
/// view of a program mapped twice, as the subsystem knows it (the low
/// view); any other address cut to 32 bits, as the 64-bit calls' do.
pub fn internal_address(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64) -> u32 {
    image_at(ctx, memory, address).map_or(address as u32, |at| at.low)
}

/// A loaded image an address is in, at either of its addresses (#1449).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageAt {
    /// Its base where the subsystem knows it (`LoadedModule::image_base`).
    pub base: u32,
    pub size: u32,
    /// The base above 4 GiB it runs at too (`high_base`).
    pub high: Option<u64>,
    /// The address as the same place at `base`.
    pub low: u32,
}

/// The loaded image `address` is in: an address below 4 GiB in a module,
/// or one in the high view of a program mapped twice (`high_base`), told
/// as the same place in the low one. None for any other address (or while
/// the module list is in use: asked from a page fault).
pub fn image_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64) -> Option<ImageAt> {
    let Ok(low) = u32::try_from(address) else {
        // Up there is no image but the program's.
        let base = ctx.image_base;
        let size = ctx.modules.try_borrow().ok()?.iter().find(|m| m.image_base == base).map(|m| m.size)?;
        let high = high_base(memory, base)?;
        let offset = address.checked_sub(high).filter(|&offset| offset < u64::from(size))?;
        return Some(ImageAt { base, size, high: Some(high), low: base + offset as u32 });
    };
    let (base, size) = ctx.modules.try_borrow().ok()?.iter().find(|m| low >= m.image_base && low < m.image_base.saturating_add(m.size)).map(|m| (m.image_base, m.size))?;
    Some(ImageAt { base, size, high: high_base(memory, base), low })
}

/// Give [va, va + size) of the image at `base` the program's `access` at
/// each address it has: the high view's pages too (`high_base`), which
/// are the same pages, so its writes there fault as at `base`.
pub fn set_access(memory: &mut dyn GuestMemory, base: u32, high: Option<u64>, va: u32, size: u32, access: PageAccess) {
    memory.set_page_access(u64::from(va), u64::from(size), access);
    if let Some(high) = high {
        memory.set_page_access(high + u64::from(va - base), u64::from(size), access);
    }
}

/// Give the pages of the loaded image at `base` the rights of their
/// protection (its sections', or VirtualProtect's where it changed them),
/// a run of one access at a time, at each address it has (`set_access`).
/// Done by the loader once it has written the image, before its code
/// runs. Nothing for an address that is no loaded module's, or headers
/// that cannot be read.
pub fn give_rights(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u32) {
    let Some(size) = ctx.modules.borrow().iter().find(|m| m.image_base == base).map(|m| m.size) else { return };
    let Some(sections) = sections(memory, base) else { return };
    let high = high_base(memory, base);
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
        set_access(memory, base, high, base.wrapping_add(index * PAGE), (next - index) * PAGE, access);
        index = next;
    }
}

#[cfg(test)]
#[path = "images_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "public_base_tests.rs"]
pub(crate) mod public_base_tests;
