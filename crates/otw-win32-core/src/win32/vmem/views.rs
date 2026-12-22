//! What Windows reports of a view of a section, and what it lets a program
//! do with one (#1378, measured by `scripts/windows-oracle/vq1378.c`).
//!
//! Each view made by MapViewOfFile, MapViewOfFileEx or NtMapViewOfSection
//! (in `ipc` for sections in the paging file, in `xp` for a file's
//! mappings) is recorded here with the protection it was mapped with, and
//! VirtualQuery, VirtualQueryEx and NtQueryVirtualMemory answer from it:
//! AllocationBase the view, AllocationProtect its protection (PAGE_READONLY
//! for FILE_MAP_READ, PAGE_WRITECOPY for FILE_MAP_COPY, ...; an image's
//! PAGE_EXECUTE_WRITECOPY), MEM_MAPPED (MEM_IMAGE for SEC_IMAGE), and a
//! region per run of pages of one protection and state, in whole pages.
//!
//! VirtualProtect, VirtualAlloc(MEM_COMMIT) and VirtualFree in a view are
//! checked against it as Windows does.
//!
//! The page tables carry a view's protection (#1408,
//! `GuestMemory::set_page_access`): a page the program may only read
//! (PAGE_READONLY, PAGE_EXECUTE, PAGE_EXECUTE_READ) faults on its write, a
//! PAGE_NOACCESS page on any access, as Windows' access violation; OTW
//! itself still fills and writes back such pages. A copy-on-write page
//! (PAGE_WRITECOPY, PAGE_EXECUTE_WRITECOPY) is the view's own memory, so
//! the program writes it without a fault; VirtualQuery tells a page it
//! wrote by its bytes (a hash kept from when it was mapped, or
//! `mapped_file`'s for a view of a file) and says PAGE_READWRITE
//! (PAGE_EXECUTE_READWRITE) of it, its own region, as Windows does after
//! the first write. A page written with the bytes it had is not told
//! apart. A view in a block of the process's heap (a 32-bit program's view
//! of a file) has the rights only of the pages wholly its own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{BTreeMap, BTreeSet};

use crate::kernel::memory::PageAccess;
use crate::win32::{ApiContext, GuestMemory};

const PAGE: u32 = 0x1000;
pub const MEM_MAPPED: u32 = 0x4_0000;
const MEM_IMAGE: u32 = 0x100_0000;
const MEM_COMMIT: u32 = 0x1000;
const MEM_RESERVE: u32 = 0x2000;
const PAGE_EXECUTE_WRITECOPY: u32 = 0x80;

pub const STATUS_SECTION_PROTECTION: u32 = 0xC000_004E;
pub const STATUS_INVALID_PAGE_PROTECTION: u32 = 0xC000_0045;
pub const STATUS_INVALID_PARAMETER_4: u32 = 0xC000_00F2;
/// NtQueryVirtualMemory's MemoryMappedFilenameInformation of a view of a
/// section in the paging file.
pub const STATUS_FILE_INVALID: u32 = 0xC000_0098;
/// ... and of memory that is no view.
pub const STATUS_INVALID_ADDRESS: u32 = 0xC000_0141;

/// A view's record.
#[derive(Clone, Debug)]
struct View {
    /// The protection it was mapped with (AllocationProtect).
    protect: u32,
    /// A view of an executable (SEC_IMAGE): MEM_IMAGE.
    image: bool,
    /// Per page: 0 reserved (a SEC_RESERVE section's page nothing
    /// committed), otherwise the page's protection.
    pages: Vec<u32>,
    /// The NT path of the file it shows; None for the paging file.
    file: Option<String>,
    /// A SEC_RESERVE section's view: the section (its id) and where in it
    /// the view starts.
    section: Option<(usize, u64)>,
    /// Its length in bytes.
    length: u32,
    /// In a block of the heap: only the pages wholly inside it are its own
    /// (to give rights to).
    in_heap: bool,
    /// The hash of each copy-on-write page as mapped (0 for the others):
    /// a page whose bytes differ was written. None for a view of a file,
    /// whose pages `mapped_file` keeps (it brings the file's changes in).
    hashes: Option<Vec<u64>>,
}

/// The views of a process, by address, and which pages of its SEC_RESERVE
/// sections are committed (by section id, offsets in the section).
#[derive(Debug, Default)]
pub struct Views {
    views: BTreeMap<u32, View>,
    committed: BTreeMap<usize, (std::sync::Weak<Pieces>, BTreeSet<u64>)>,
}

type Pieces = std::sync::Mutex<BTreeMap<u64, std::sync::Arc<crate::kernel::memory::SharedMemory>>>;

/// What a view is of.
pub enum Kind {
    /// A committed section (SEC_COMMIT, a file).
    Committed,
    /// A committed section's view in a block of the process's heap.
    InHeap,
    /// A SEC_RESERVE section (its pieces) from `offset`.
    Reserved { section: crate::win32::kobj::Pieces, offset: u64 },
    /// An executable laid out at the view (SEC_IMAGE): each page's
    /// protection.
    Image(Vec<u32>),
}

/// A refusal: the Win32 error and, where measured, the NTSTATUS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused {
    pub error: u32,
    pub status: Option<u32>,
}

fn refused(status: u32) -> Refused {
    Refused { error: 87, status: Some(status) }
}

/// Remember the view at `base`, `length` bytes, mapped with page
/// protection `protect` (its memory filled), `file` the NT path of its
/// file, and give its pages their rights.
pub fn record(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u32, length: u32, protect: u32, kind: Kind, file: Option<String>) {
    let count = (length.max(1) as u64).div_ceil(u64::from(PAGE)) as usize;
    let in_heap = matches!(kind, Kind::InHeap);
    let mut shared = ctx.shared.borrow_mut();
    let state = &mut shared.vmem.views;
    let (pages, image, section) = match kind {
        Kind::Committed | Kind::InHeap => (vec![protect; count], false, None),
        Kind::Reserved { section, offset } => {
            // (A section's id is its address: one gone leaves its pages.)
            let id = std::sync::Arc::as_ptr(&section) as usize;
            let entry = state.committed.entry(id).or_insert_with(|| (std::sync::Arc::downgrade(&section), BTreeSet::new()));
            if entry.0.upgrade().is_none_or(|alive| !std::sync::Arc::ptr_eq(&alive, &section)) {
                *entry = (std::sync::Arc::downgrade(&section), BTreeSet::new());
            }
            let committed = &entry.1;
            let pages = (0..count).map(|i| if committed.contains(&(offset + (i as u64) * u64::from(PAGE))) { protect } else { 0 }).collect();
            (pages, false, Some((id, offset)))
        }
        Kind::Image(mut pages) => {
            pages.resize(count, 0x02);
            (pages, true, None)
        }
    };
    let protect = if image { PAGE_EXECUTE_WRITECOPY } else { protect };
    let own_hashes = image || file.is_none();
    drop(shared);
    let hashes = own_hashes.then(|| {
        (0..count).map(|i| if copy_on_write(pages[i]) { page_hash(memory, base, length, i).unwrap_or(0) } else { 0 }).collect()
    });
    let view = View { protect, image, pages, file, section, length, in_heap, hashes };
    // (A new view's pages have every right already.)
    if view.pages.iter().any(|&p| access_of(p) != PageAccess::ReadWrite) {
        give_rights(memory, base, &view, 0, count);
    }
    ctx.shared.borrow_mut().vmem.views.views.insert(base, view);
}

/// Forget the view at `base` (to be unmapped): its pages get every right
/// back (a heap block's go back to the heap).
pub fn forget(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u32) {
    let removed = ctx.shared.borrow_mut().vmem.views.views.remove(&base);
    if let Some(view) = removed {
        if view.pages.iter().any(|&p| access_of(p) != PageAccess::ReadWrite) {
            let (start, end) = own_pages(base, &view, 0, view.pages.len());
            if start < end {
                memory.set_page_access(start, end - start, PageAccess::ReadWrite);
            }
        }
    }
}

/// Whether a page protection is copy-on-write.
fn copy_on_write(protect: u32) -> bool {
    matches!(protect & 0xFF, 0x08 | 0x80)
}

/// What the program may do with a page of this protection (0: a
/// reserved page, left as it is). Copy-on-write pages are the view's own
/// memory: written without a fault.
fn access_of(protect: u32) -> PageAccess {
    match protect & 0xFF {
        0x01 => PageAccess::NoAccess,
        0x02 | 0x10 | 0x20 => PageAccess::ReadOnly,
        _ => PageAccess::ReadWrite,
    }
}

/// The hash of page `index` of the view at `base` (`length` bytes).
fn page_hash(memory: &mut dyn GuestMemory, base: u32, length: u32, index: usize) -> Option<u64> {
    let start = index as u32 * PAGE;
    let n = length.saturating_sub(start).min(PAGE) as usize;
    memory.read_bytes(base.wrapping_add(start), n).map(|bytes| crate::win32::mapped_file::hash(&bytes))
}

/// The addresses [start, end) of the whole pages that are the view's own
/// among its pages [first, end): all of them, but in a heap block only
/// those wholly inside it.
fn own_pages(base: u32, view: &View, first: usize, end: usize) -> (u64, u64) {
    let page = u64::from(PAGE);
    let from = u64::from(base) + first as u64 * page;
    let to = u64::from(base) + end as u64 * page;
    if !view.in_heap {
        return (from, to);
    }
    let to = to.min(u64::from(base) + u64::from(view.length));
    (from.next_multiple_of(page), to & !(page - 1))
}

/// Give the pages [first, end) of the view at `base` the rights their
/// protections give (#1408), a run of one access at a time. In a heap
/// block a page spans two of the view's: the more of their rights.
fn give_rights(memory: &mut dyn GuestMemory, base: u32, view: &View, first: usize, end: usize) {
    let (start, stop) = own_pages(base, view, first, end);
    let rank = |a: PageAccess| match a {
        PageAccess::NoAccess => 0,
        PageAccess::ReadOnly => 1,
        PageAccess::ReadWrite => 2,
    };
    let access_at = |at: u64| {
        let offset = at - u64::from(base);
        let first = (offset / u64::from(PAGE)) as usize;
        let last = ((offset + u64::from(PAGE) - 1) / u64::from(PAGE)) as usize;
        (first..=last.min(view.pages.len() - 1)).map(|i| access_of(view.pages[i])).max_by_key(|&a| rank(a)).unwrap_or(PageAccess::ReadWrite)
    };
    let mut at = start;
    while at < stop {
        let access = access_at(at);
        let mut next = at + u64::from(PAGE);
        while next < stop && access_at(next) == access {
            next += u64::from(PAGE);
        }
        memory.set_page_access(at, next - at, access);
        at = next;
    }
}

/// The protection VirtualQuery says page `index` of the view at `base`
/// has: a copy-on-write page the program wrote is PAGE_READWRITE
/// (PAGE_EXECUTE_READWRITE), as on Windows after its first write.
fn seen(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u32, view: &View, index: usize) -> u32 {
    let page = view.pages[index];
    if !copy_on_write(page) {
        return page;
    }
    let written = match &view.hashes {
        Some(hashes) => page_hash(memory, base, view.length, index).is_some_and(|now| now != hashes[index]),
        None => crate::win32::mapped_file::page_written(ctx, memory, base, index).unwrap_or(false),
    };
    if !written {
        return page;
    }
    page & !0xFF | if page & 0xFF == 0x80 { 0x40 } else { 0x04 }
}

fn find(views: &Views, address: u32) -> Option<(u32, &View)> {
    let (&base, view) = views.views.range(..=address).next_back()?;
    ((address - base) / PAGE < view.pages.len() as u32).then_some((base, view))
}

/// Whether `address` is in a recorded view.
pub fn contains(ctx: &ApiContext, address: u32) -> bool {
    find(&ctx.shared.borrow().vmem.views, address).is_some()
}

/// MEMORY_BASIC_INFORMATION's values (base, allocation base, allocation
/// protection, size, state, protection, type) for `address` in a view.
pub fn query(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32) -> Option<[u32; 7]> {
    let (base, view) = {
        let shared = ctx.shared.borrow();
        let (base, view) = find(&shared.vmem.views, address)?;
        (base, view.clone())
    };
    let index = ((address - base) / PAGE) as usize;
    let page = seen(ctx, memory, base, &view, index);
    let run = (index..view.pages.len()).take_while(|&i| seen(ctx, memory, base, &view, i) == page).count() as u32;
    Some([
        base + index as u32 * PAGE,
        base,
        view.protect,
        run * PAGE,
        if page == 0 { MEM_RESERVE } else { MEM_COMMIT },
        page,
        if view.image { MEM_IMAGE } else { MEM_MAPPED },
    ])
}

/// Whether a view mapped with `view` (its AllocationProtect) may have its
/// pages made `new`: NtProtectVirtualMemory's (and VirtualAlloc's) verdict
/// as measured (`vq1378.c`). A writable protection needs a writable view,
/// an executable one an executable view, any but PAGE_NOACCESS a view that
/// is not PAGE_NOACCESS; copy-on-write needs only a readable view.
/// PAGE_GUARD may be added; PAGE_NOCACHE and PAGE_WRITECOMBINE may not.
pub fn allows(view: u32, new: u32) -> Result<(), Refused> {
    if new & 0x600 != 0 {
        return Err(refused(STATUS_INVALID_PARAMETER_4));
    }
    let base = new & 0xFF;
    if base == 0 {
        return Err(refused(STATUS_INVALID_PAGE_PROTECTION));
    }
    let writable = |p: u32| p & (0x04 | 0x40) != 0;
    let executable = |p: u32| p & 0xF0 != 0;
    let view = view & 0xFF;
    let fits = (!writable(base) || writable(view)) && (!executable(base) || executable(view)) && (base == 0x01 || view != 0x01);
    if fits { Ok(()) } else { Err(refused(STATUS_SECTION_PROTECTION)) }
}

/// What a page of `view` becomes for `new`: an image's writable pages are
/// copy-on-write (PAGE_READWRITE asked, PAGE_WRITECOPY given, and checked
/// as that).
fn given(view: &View, new: u32) -> u32 {
    if !view.image {
        return new;
    }
    match new & 0xFF {
        0x04 => new & !0xFF | 0x08,
        0x40 => new & !0xFF | 0x80,
        _ => new,
    }
}

/// The view at `address` and the pages [first, end) of it; Err(487) if
/// they run past its end.
fn pages_of(views: &Views, address: u32, size: u32) -> Option<Result<(u32, usize, usize), Refused>> {
    let (base, view) = find(views, address)?;
    let first = (address - base) / PAGE;
    let end = (u64::from(address - base) + u64::from(size.max(1))).div_ceil(u64::from(PAGE));
    if end > view.pages.len() as u64 {
        return Some(Err(Refused { error: 487, status: None }));
    }
    Some(Ok((base, first as usize, end as usize)))
}

/// NtProtectVirtualMemory's verdict on [address, address + size) made
/// `new`, for an address in a view; None for one that is not.
pub fn check_protect(ctx: &ApiContext, address: u32, size: u32, new: u32) -> Option<Result<(), Refused>> {
    let shared = ctx.shared.borrow();
    let views = &shared.vmem.views;
    Some(pages_of(views, address, size)?.and_then(|(base, _, _)| {
        let view = &views.views[&base];
        allows(view.protect, given(view, new))
    }))
}

/// VirtualProtect in a view: the first page's old protection, or the
/// refusal; None for an address that is no view's. (Reserved pages keep
/// being reserved.) The pages get the rights of their new protection.
pub fn protect(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32, size: u32, new: u32) -> Option<Result<u32, Refused>> {
    let before = {
        let shared = ctx.shared.borrow();
        find(&shared.vmem.views, address).map(|(_, view)| view.pages.clone())
    };
    let result = protect_record(ctx, address, size, new)?;
    if result.is_ok() {
        let shared = ctx.shared.borrow();
        if let Some(Ok((base, first, end))) = pages_of(&shared.vmem.views, address, size) {
            let mut view = shared.vmem.views.views[&base].clone();
            drop(shared);
            give_rights(memory, base, &view, first, end);
            // A page made copy-on-write now: written from what it holds now.
            if let (Some(hashes), Some(before)) = (view.hashes.as_mut(), before) {
                let mut changed = false;
                for i in first..end {
                    if copy_on_write(view.pages[i]) && !copy_on_write(before[i]) {
                        hashes[i] = page_hash(memory, base, view.length, i).unwrap_or(0);
                        changed = true;
                    }
                }
                if changed {
                    if let Some(kept) = ctx.shared.borrow_mut().vmem.views.views.get_mut(&base) {
                        kept.hashes = view.hashes;
                    }
                }
            }
        }
    }
    Some(result)
}

fn protect_record(ctx: &ApiContext, address: u32, size: u32, new: u32) -> Option<Result<u32, Refused>> {
    let mut shared = ctx.shared.borrow_mut();
    let views = &mut shared.vmem.views;
    let (base, first, end) = match pages_of(views, address, size)? {
        Ok(found) => found,
        Err(refusal) => return Some(Err(refusal)),
    };
    let view = views.views.get_mut(&base)?;
    if let Err(refusal) = allows(view.protect, given(view, new)) {
        return Some(Err(refusal));
    }
    let old = view.pages[first];
    let page = given(view, new);
    for state in &mut view.pages[first..end] {
        if *state != 0 {
            *state = page;
        }
    }
    Some(Ok(old))
}

/// VirtualAlloc(address, size, kind, protect) in a view: its pages
/// committed with `protect` (a SEC_RESERVE section's for every view of
/// it), the first page's address; None for an address that is no view's.
/// Reserving there is ERROR_INVALID_ADDRESS, as is running past the view.
pub fn commit(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32, size: u32, kind: u32, protect: u32) -> Option<Result<u32, u32>> {
    let result = commit_record(ctx, address, size, kind, protect)?;
    if result.is_ok() {
        let shared = ctx.shared.borrow();
        if let Some(Ok((base, first, end))) = pages_of(&shared.vmem.views, address, size) {
            let view = shared.vmem.views.views[&base].clone();
            drop(shared);
            give_rights(memory, base, &view, first, end);
        }
    }
    Some(result)
}

fn commit_record(ctx: &ApiContext, address: u32, size: u32, kind: u32, protect: u32) -> Option<Result<u32, u32>> {
    let mut shared = ctx.shared.borrow_mut();
    let views = &mut shared.vmem.views;
    let found = pages_of(views, address, size)?;
    if kind & MEM_RESERVE != 0 || kind & MEM_COMMIT == 0 {
        return Some(Err(487));
    }
    let (base, first, end) = match found {
        Ok(found) => found,
        Err(refusal) => return Some(Err(refusal.error)),
    };
    let view = views.views.get_mut(&base)?;
    if let Err(refusal) = allows(view.protect, given(view, protect)) {
        return Some(Err(refusal.error));
    }
    let page = given(view, protect);
    view.pages[first..end].fill(page);
    if let Some((section, offset)) = view.section {
        if let Some((_, set)) = views.committed.get_mut(&section) {
            set.extend((first..end).map(|i| offset + (i as u64) * u64::from(PAGE)));
        }
    }
    Some(Ok(base + first as u32 * PAGE))
}

/// VirtualFree in a view: neither decommitting nor releasing is allowed
/// (ERROR_INVALID_PARAMETER); None for an address that is no view's.
pub fn free(ctx: &ApiContext, address: u32) -> Option<u32> {
    contains(ctx, address).then_some(87)
}

/// MemoryMappedFilenameInformation for `address`: the NT path of the file
/// a view shows, or the status (a view of the paging file:
/// STATUS_FILE_INVALID; no view: STATUS_INVALID_ADDRESS).
pub fn file_name(ctx: &ApiContext, address: u32) -> Result<String, u32> {
    let shared = ctx.shared.borrow();
    match find(&shared.vmem.views, address) {
        Some((_, view)) => view.file.clone().ok_or(STATUS_FILE_INVALID),
        None => Err(STATUS_INVALID_ADDRESS),
    }
}

/// NtQueryVirtualMemory(MemoryMappedFilenameInformation) for `address`
/// into `buffer` (`length` bytes, the size needed or written to
/// `returned`): a UNICODE_STRING followed by its text and a NUL, the
/// status. Measured (`vq1378.c`): too short for the text
/// STATUS_BUFFER_OVERFLOW, too short for the UNICODE_STRING (0 bytes)
/// STATUS_INFO_LENGTH_MISMATCH, each telling the size needed; a view of
/// the paging file STATUS_FILE_INVALID, memory that is no view
/// STATUS_INVALID_ADDRESS, the size untouched, but for a 32-bit program,
/// told 8 more than its buffer (WOW64's answer, measured with a 4 KiB one).
pub fn mapped_file_name_information(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32, buffer: u32, length: u32, returned: u32) -> u32 {
    let width = memory.ptr_size();
    let head = 2 * width;
    let name = match file_name(ctx, address) {
        Ok(name) => name,
        Err(status) => {
            if width == 4 && returned != 0 {
                let _ = memory.write_u32(returned, length.saturating_add(8));
            }
            return status;
        }
    };
    let text: Vec<u16> = name.encode_utf16().collect();
    let bytes = 2 * text.len() as u32;
    let needed = head + bytes + 2;
    if returned != 0 {
        let _ = memory.write_ptr(returned, u64::from(needed));
    }
    if length < head {
        return 0xC000_0004; // STATUS_INFO_LENGTH_MISMATCH
    }
    if length < needed {
        return 0x8000_0005; // STATUS_BUFFER_OVERFLOW
    }
    let _ = memory.write_u32(buffer, bytes | (bytes + 2) << 16);
    if width == 8 {
        let _ = memory.write_u32(buffer + 4, 0);
    }
    let _ = memory.write_ptr(buffer + width, u64::from(buffer + head));
    crate::win32::unicode::write_wide(memory, buffer + head, &text, true);
    0
}

/// The NT path (`\Device\HarddiskVolume1\...`) of the file open as
/// `handle`, if OTW knows its path.
pub fn nt_path_of_file(ctx: &ApiContext, handle: u32) -> Option<String> {
    let path = ctx.shared.borrow().file_paths.get(&handle).cloned()?;
    let absolute = crate::win32::crt::absolute(ctx, &path);
    Some(crate::win32::procs::api::device_path(&String::from_utf8_lossy(&absolute)))
}

/// The protection of each page of an image laid out at `base`, `length`
/// bytes, as a view of it shows them: the headers read-only, each
/// section's pages by its characteristics: executable and writable
/// PAGE_EXECUTE_WRITECOPY, executable PAGE_EXECUTE_READ, writable
/// PAGE_WRITECOPY, else PAGE_READONLY.
pub fn image_pages(memory: &mut dyn GuestMemory, base: u32, length: u32) -> Vec<u32> {
    let count = (length.max(1) as u64).div_ceil(u64::from(PAGE)) as usize;
    let mut pages = vec![0x02; count];
    let headers = (|| {
        let pe = base.checked_add(memory.read_u32(base + 0x3C)?)?;
        let sections = memory.read_u32(pe + 4)? >> 16;
        let first = pe + 24 + (memory.read_u32(pe + 20)? & 0xFFFF);
        let mut found = Vec::new();
        for index in 0..sections.min(96) {
            let header = first + index * 40;
            let virtual_size = memory.read_u32(header + 8)?;
            let rva = memory.read_u32(header + 12)?;
            let raw = memory.read_u32(header + 16)?;
            let flags = memory.read_u32(header + 36)?;
            found.push((rva, if virtual_size != 0 { virtual_size } else { raw }, flags));
        }
        Some(found)
    })();
    for (rva, size, flags) in headers.unwrap_or_default() {
        let protect = match (flags & 0x2000_0000 != 0, flags & 0x8000_0000 != 0) {
            (true, true) => 0x80,
            (true, false) => 0x20,
            (false, true) => 0x08,
            (false, false) => 0x02,
        };
        let first = (rva / PAGE) as usize;
        let end = ((u64::from(rva) + u64::from(size)).div_ceil(u64::from(PAGE)) as usize).min(count);
        if first < end {
            pages[first..end].fill(protect);
        }
    }
    pages
}

#[cfg(test)]
#[path = "views_tests.rs"]
mod tests;
