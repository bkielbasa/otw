//! Virtual memory as Windows NT manages it, for 32- and 64-bit processes:
//! reservations at 64 KiB granularity anywhere in the address space, at
//! the address the program asks for when it names one, with pages
//! committed and decommitted inside them, and `VirtualQuery` describing
//! free, reserved and committed ranges.
//!
//! A reservation is mapped in the CPU whole; commitment is bookkeeping (a
//! reserved page is readable, where Windows would fault).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::win32::{ApiContext, GuestMemory};

const PAGE: u32 = 0x1000;
const GRANULARITY: u32 = 0x1_0000;
const MEM_COMMIT: u32 = 0x1000;
const MEM_RESERVE: u32 = 0x2000;
const MEM_DECOMMIT: u32 = 0x4000;
const MEM_RELEASE: u32 = 0x8000;
const MEM_FREE: u32 = 0x1_0000;
const MEM_PRIVATE: u32 = 0x2_0000;
const MEM_IMAGE: u32 = 0x100_0000;

#[derive(Clone, Debug)]
struct Region {
    size: u32,
    protect: u32,
    /// Per page: 0 reserved, otherwise the page's protection.
    pages: Vec<u32>,
}

#[derive(Debug, Default)]
pub struct State {
    regions: BTreeMap<u32, Region>,
    high: BTreeMap<u64, HighRegion>,
    /// The high reservations that are copy-on-write views of files
    /// (#2525, `high_views`).
    high_views: std::collections::BTreeSet<u64>,
    /// Bytes of high reservations mirrored at their low halves past their
    /// windows (`commit_high`, at most EXTRA_ALIAS_LIMIT).
    extra_alias: u64,
    /// The next free 4 GiB slot above the low space, for high reservations.
    next_slot: u64,
    /// Pages of loaded images whose protection was changed (a writable one
    /// kept as copy-on-write, as Windows keeps it: `images`).
    image_pages: BTreeMap<u32, u32>,
    /// Copy-on-write pages of loaded images not known to be written yet:
    /// their hash when they became so (#1448, `images::written`).
    image_hashes: BTreeMap<u32, u64>,
    /// Pages of loaded images written since they were laid out (by the
    /// loader or the program): their own copy, PAGE_READWRITE where
    /// copy-on-write.
    image_written: std::collections::BTreeSet<u32>,
    /// The protection of memory outside reservations and images (heap
    /// memory given to VirtualProtect, views of reserved sections):
    /// start to (end, protection), not overlapping.
    ranges: BTreeMap<u32, (u32, u32)>,
    /// A heap was made with HEAP_CREATE_ENABLE_EXECUTE: code may run in
    /// heap memory (OTW's heaps share their pages).
    pub executable_heap: bool,
    /// Views of sections, as Windows reports them (#1378).
    pub views: views::Views,
    /// Guard pages (PAGE_GUARD) not yet touched, kept from the program
    /// (#2073, `guard`).
    guards: std::collections::BTreeSet<u64>,
    /// Which reservations are placeholders, and what replaced one
    /// (#2801, `placeholders`).
    holds: placeholders::Holds,
}

pub mod placeholders;

pub mod views;

pub mod guard;

pub mod images;

pub mod mapped_name;

pub mod spans;

pub mod high_views;

mod high_pieces;
pub use high_pieces::decommit_high;

#[cfg(test)]
#[path = "vmem/decommit_tests.rs"]
mod decommit_tests;

#[cfg(test)]
#[path = "vmem/spans_tests.rs"]
mod spans_tests;

#[cfg(test)]
#[path = "vmem/charge_tests.rs"]
mod charge_tests;

#[cfg(test)]
#[path = "vmem/slot_tests.rs"]
mod slot_tests;

/// PAGE_EXECUTE, _READ, _READWRITE, _WRITECOPY.
pub fn runs(protect: u32) -> bool {
    protect & 0xF0 != 0
}

/// Give [start, end) protection `protect` (or forget it, with None) in a
/// map of ranges, splitting those it cuts.
fn set_range(ranges: &mut BTreeMap<u32, (u32, u32)>, start: u32, end: u32, protect: Option<u32>) {
    if start >= end {
        return;
    }
    let cut: Vec<(u32, (u32, u32))> = ranges.range(..end).filter(|(_, &(e, _))| e > start).map(|(&s, &v)| (s, v)).collect();
    for (s, (e, p)) in cut {
        ranges.remove(&s);
        if s < start {
            ranges.insert(s, (start, p));
        }
        if e > end {
            ranges.insert(end, (e, p));
        }
    }
    if let Some(protect) = protect {
        ranges.insert(start, (end, protect));
    }
}

fn range_at(ranges: &BTreeMap<u32, (u32, u32)>, address: u32) -> Option<u32> {
    let (_, &(end, protect)) = ranges.range(..=address).next_back()?;
    (address < end).then_some(protect)
}

/// The fixed heap range (`[start, end)`) that `page` lies in, if any.
fn heap_span(page: u32, x64: bool) -> Option<(u32, u32)> {
    use crate::kernel::memory::{HEAP64_EXTRA_BASE, HEAP64_EXTRA_SIZE, HEAP_BASE, HEAP_SIZE};
    if (HEAP_BASE..HEAP_BASE + HEAP_SIZE).contains(&page) {
        Some((HEAP_BASE, HEAP_BASE + HEAP_SIZE))
    } else if x64 && (HEAP64_EXTRA_BASE..HEAP64_EXTRA_BASE + HEAP64_EXTRA_SIZE).contains(&page) {
        Some((HEAP64_EXTRA_BASE, HEAP64_EXTRA_BASE + HEAP64_EXTRA_SIZE))
    } else {
        None
    }
}

/// The allocation protection of a mapped page outside reservations,
/// stacks and images: PAGE_READWRITE on the heap unless a heap was made
/// with HEAP_CREATE_ENABLE_EXECUTE, PAGE_EXECUTE_READWRITE for OTW's own
/// code and data (#2730).
fn mapped_protect(shared: &crate::win32::SharedState, page: u32) -> u32 {
    if heap_span(page, shared.x64).is_some() && !shared.vmem.executable_heap { 0x04 } else { 0x40 }
}

/// From `page` up to `span_end` (in `(page, 1 << 32]`), the protection
/// `VirtualQuery` reports and the length in bytes of the run sharing it,
/// given `default` outside `ranges`.
fn mapped_run(ranges: &BTreeMap<u32, (u32, u32)>, page: u32, span_end: u64, default: u32) -> (u32, u32) {
    let range_end = |end: u32| if end == u32::MAX { 1 << 32 } else { u64::from(end) };
    let protect = range_at(ranges, page).unwrap_or(default);
    let mut cursor = match ranges.range(..=page).next_back() {
        Some((_, &(end, _))) if page < end => range_end(end).min(span_end),
        _ => u64::from(page),
    };
    let mut stopped = false;
    if cursor < span_end {
        for (&start, &(end, entry_protect)) in ranges.range(cursor as u32..) {
            let start = u64::from(start);
            if start >= span_end {
                break;
            }
            if start > cursor {
                if protect != default {
                    stopped = true;
                    break;
                }
                cursor = start;
            }
            if entry_protect != protect {
                stopped = true;
                break;
            }
            cursor = range_end(end).min(span_end);
        }
    }
    if !stopped && protect == default {
        cursor = span_end;
    }
    let end = cursor.max(u64::from(page) + u64::from(PAGE)).min(span_end);
    (protect, (end - u64::from(page)) as u32)
}

/// Whether code may run at `address` (DEP): for reservations, images,
/// VirtualAlloc blocks and heap memory, from their protection; None for
/// memory OTW does not describe (the CPU back end decides).
pub fn executable(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64) -> Option<bool> {
    // The high view of a program mapped twice (#129): as its low view.
    let address = match u32::try_from(address) {
        Ok(_) => address,
        Err(_) => u64::from(images::image_at(ctx, memory, address)?.low),
    };
    let page = u32::try_from(address).ok()? & !(PAGE - 1);
    let x64;
    {
        // Asked from a page fault, which may come in a callback made while
        // the subsystem has its state out: then the back end decides.
        let shared = ctx.shared.try_borrow().ok()?;
        x64 = shared.x64;
        if let Some((base, region)) = find(&shared.vmem, page) {
            let state = region.pages[((page - base) / PAGE) as usize];
            return Some(runs(if state == 0 { region.protect } else { state }));
        }
        if let Some(&protect) = shared.vmem.image_pages.get(&page) {
            return Some(runs(protect));
        }
        if let Some(protect) = range_at(&shared.vmem.ranges, page) {
            return Some(runs(protect));
        }
    }
    let image = ctx.modules.try_borrow().ok()?.iter().any(|m| page >= m.image_base && page < m.image_base.saturating_add(m.size));
    if image {
        // (Written or not: as executable.)
        return image_kept_protection(ctx, memory, page).map(runs);
    }
    heap_span(page, x64).map(|_| ctx.shared.try_borrow().map_or(true, |shared| shared.vmem.executable_heap))
}

/// A reservation too large for the 4 GiB OTW keeps a process in (the
/// WebAssembly sandboxes Firefox reserves 16 GiB each for, touching a few
/// megabytes), or asked for at an address above 4 GiB (SpiderMonkey's JIT
/// code): it lies above 4 GiB and is mapped piecewise as it is
/// committed. Its low 32 bits match a window reserved in the low space,
/// where the first `ALIAS_SIZE` bytes are mirrored: OTW reads guest memory
/// through 32-bit addresses, so a pointer into the reservation handed to
/// OTW (to `memcpy`, say) is cut to its low half and lands in the mirror.
#[derive(Debug)]
struct HighRegion {
    size: u64,
    alias: Option<u32>,
    /// Committed pieces: start to length.
    chunks: BTreeMap<u64, u64>,
    /// The protection it was reserved with (VirtualQuery's
    /// AllocationProtect).
    protect: u32,
    /// Its pieces past the window also mirrored at their own low halves
    /// (`commit_high`).
    mirrored: std::collections::BTreeSet<u64>,
    /// The parts of the pieces decommitted since (they stay mapped; not
    /// committed, for VirtualQuery, the working set and the commit
    /// charge, until committed again: #2341).
    decommitted: spans::Spans,
}

/// The most the pieces of high reservations past their windows are
/// mirrored at their low halves, all together.
const EXTRA_ALIAS_LIMIT: u64 = 0x4000_0000;

const ALIAS_SIZE: u32 = 0x400_0000;
/// Reservations at least this large go above 4 GiB.
pub const HIGH_THRESHOLD: u64 = 0x1_0000_0000;

fn find(state: &State, address: u32) -> Option<(u32, &Region)> {
    let (&base, region) = state.regions.range(..=address).next_back()?;
    (address < base + region.size).then_some((base, region))
}

/// VirtualAlloc(address, size, type, protect): the region's address, or 0
/// with the error.
pub fn alloc(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32, size: u32, kind: u32, protect: u32) -> Result<u32, u32> {
    // MEM_RESET and MEM_RESET_UNDO: neither reserves nor commits (#2340).
    if kind & crate::win32::reset::KINDS != 0 {
        return crate::win32::reset::virtual_alloc(ctx, memory, u64::from(address), u64::from(size), kind, protect).map(|at| at as u32);
    }
    // (Placeholders are VirtualAlloc2's, #2801.)
    if size == 0 || kind & (placeholders::MEM_RESERVE_PLACEHOLDER | placeholders::MEM_REPLACE_PLACEHOLDER) != 0 {
        return Err(87);
    }
    // MEM_WRITE_WATCH: OTW does not watch writes (#2260).
    if let Some(error) = crate::win32::smallapi::write_watch_refused(kind, ctx.shared.borrow().x64) {
        return Err(error);
    }
    // Committing in a view (of a reserved section: the .NET runtime's
    // code, mapped twice): its memory is there already; the view says
    // which protections it takes (#1378).
    if address != 0 {
        if let Some(committed) = views::commit(ctx, memory, address, size, kind, protect) {
            let start = committed?;
            let end = (address as u64 + size as u64).next_multiple_of(PAGE as u64).min(u32::MAX as u64) as u32;
            memory.protection_changed(start as u64, (end - start) as u64);
            set_range(&mut ctx.shared.borrow_mut().vmem.ranges, start, end, Some(protect));
            return Ok(start);
        }
    }
    if address != 0 && crate::win32::ipc::in_reserved_view(ctx, address) {
        if kind & MEM_COMMIT == 0 {
            return Err(487);
        }
        memory.protection_changed((address & !(PAGE - 1)) as u64, size as u64);
        set_range(&mut ctx.shared.borrow_mut().vmem.ranges, address & !(PAGE - 1), (address + size + PAGE - 1) & !(PAGE - 1), Some(protect));
        return Ok(address & !(PAGE - 1));
    }
    // Committing pages of a thread's stack: OTW maps a stack whole, so
    // they are there. The .NET Framework's runtime, started by a native
    // host, commits the reserved part of the thread's stack before it
    // runs managed code on it (#444); refused, ICLRRuntimeHost::Start
    // failed with E_FAIL (a 64-bit host: a fail-fast, stack overflow).
    if address != 0 && kind & MEM_COMMIT != 0 && kind & MEM_RESERVE == 0 {
        if let Some((_, base)) = thread_stack(ctx, memory, address) {
            if address as u64 + size as u64 <= base.next_multiple_of(PAGE) as u64 {
                guard::mark(ctx, memory, u64::from(address), u64::from(address) + u64::from(size), protect);
                return Ok(address & !(PAGE - 1));
            }
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    // Committing inside a reservation.
    if address != 0 {
        if let Some((base, region)) = find(&shared.vmem, address) {
            // Reserving what is reserved already fails, MEM_COMMIT or not:
            // an allocator asking for an address of its choosing must not
            // be handed someone else's memory (#172).
            // (Nor is a placeholder committed in, #2801.)
            if kind & MEM_COMMIT == 0 || kind & MEM_RESERVE != 0 || placeholders::is_in(&shared.vmem, u64::from(address)) {
                return Err(487); // ERROR_INVALID_ADDRESS
            }
            let start = address & !(PAGE - 1);
            let end = (address as u64 + size as u64 + PAGE as u64 - 1) as u32 & !(PAGE - 1);
            if end > base + region.size {
                return Err(487);
            }
            let first = ((start - base) / PAGE) as usize;
            let last = ((end - base) / PAGE) as usize;
            let region = shared.vmem.regions.get_mut(&base).expect("found region");
            // Committing pages already committed gives them the new
            // protection too (JITs commit code pages PAGE_EXECUTE_READ).
            for page in &mut region.pages[first..last] {
                *page = protect.max(1);
            }
            drop(shared);
            // (Charged where the commit charge is counted, the pages not
            // charged yet: #2341. Counted, never refused below 4 GiB.)
            let _ = memory.commit_at(u64::from(start), u64::from(end - start));
            memory.protection_changed(start as u64, (end - start) as u64);
            guard::mark(ctx, memory, u64::from(start), u64::from(end), protect);
            return Ok(start);
        }
    }
    if kind & (MEM_RESERVE | MEM_COMMIT) == 0 {
        return Err(87);
    }
    drop(shared);
    let length = size.checked_add(PAGE - 1).ok_or(8u32)? & !(PAGE - 1);
    let (base, length) = if address != 0 {
        let base = address & !(GRANULARITY - 1);
        let length = (address - base).checked_add(size).and_then(|n| n.checked_add(PAGE - 1)).ok_or(487u32)? & !(PAGE - 1);
        (place(ctx, memory, base, length)?, length)
    } else {
        (place(ctx, memory, 0, length)?, length)
    };
    let committed = if kind & MEM_COMMIT != 0 { protect.max(1) } else { 0 };
    let region = Region { size: length, protect, pages: vec![committed; (length / PAGE) as usize] };
    ctx.shared.borrow_mut().vmem.regions.insert(base, region);
    if committed != 0 {
        let _ = memory.commit_at(u64::from(base), u64::from(length));
    }
    if committed & guard::PAGE_GUARD != 0 {
        guard::mark(ctx, memory, u64::from(base), u64::from(base) + u64::from(length), committed);
    }
    Ok(if address != 0 && kind & MEM_COMMIT != 0 { address & !(PAGE - 1) } else { base })
}

/// Address space for an allocation of `length` bytes (whole pages) of its
/// own: at `address` (on 64 KiB) if not 0, else where there is room, on
/// the 64 KiB allocation granularity, as VirtualAlloc reserves and
/// MapViewOfFile maps a view (#1409). Mapped in the CPU whole; the
/// caller records what it is. Err: ERROR_INVALID_ADDRESS where something
/// is at `address`, ERROR_NOT_ENOUGH_MEMORY where there is no room.
pub fn place(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32, length: u32) -> Result<u32, u32> {
    if address != 0 {
        return if memory.map_exact(address, length) { Ok(address) } else { Err(487) };
    }
    // Large reservations go high in a 64-bit process, keeping the low
    // space for the rest; a 32-bit one has its 2 GiB (not large address
    // aware: addresses above 2 GiB would be negative).
    let x64 = ctx.shared.borrow().x64;
    let preferred = if x64 && length >= 0x1000_0000 { 0x8000_0000 } else { crate::kernel::memory::POOL_BASE };
    match memory.map_region(preferred, length) {
        Some(base) if base % GRANULARITY == 0 => Ok(base),
        Some(base) => {
            // Kept on 64 KiB boundaries.
            memory.unmap(base, length);
            let aligned = base.checked_add(GRANULARITY - 1).ok_or(8u32)? & !(GRANULARITY - 1);
            if memory.map_exact(aligned, length) {
                return Ok(aligned);
            }
            // Something at the boundary after a gap (the rest of a small
            // view's granule, #1482): room for the length and a granule
            // more, which holds a boundary with the length after it.
            let wider = length.checked_add(GRANULARITY - PAGE).ok_or(8u32)?;
            let base = memory.map_region(preferred, wider).ok_or(8u32)?;
            memory.unmap(base, wider);
            let aligned = base.checked_add(GRANULARITY - 1).ok_or(8u32)? & !(GRANULARITY - 1);
            if !memory.map_exact(aligned, length) {
                return Err(8);
            }
            Ok(aligned)
        }
        None => Err(8), // ERROR_NOT_ENOUGH_MEMORY
    }
}

/// Address space below 4 GiB for a stack of `size` bytes (whole pages) that
/// a thread of OTW's is lent for a callback (`callback_stacks`, #2595), its
/// lowest address: a reservation as VirtualAlloc's, readable and writable
/// whole, but with no commit charged, as for a thread's own stack (its
/// pages come when touched). `free` with MEM_RELEASE unmaps it. None: no
/// room.
pub(crate) fn alloc_stack(ctx: &ApiContext, memory: &mut dyn GuestMemory, size: u32) -> Option<u32> {
    const PAGE_READWRITE: u32 = 4;
    let low = place(ctx, memory, 0, size).ok()?;
    let region = Region { size, protect: PAGE_READWRITE, pages: vec![PAGE_READWRITE; (size / PAGE) as usize] };
    ctx.shared.borrow_mut().vmem.regions.insert(low, region);
    Some(low)
}

/// The 64 KiB allocation granularity: where a view or a reservation
/// starts, and what a view's file offset is a multiple of.
pub const ALLOCATION_GRANULARITY: u32 = GRANULARITY;

/// VirtualFree(address, size, type).
/// The least a process's heap grows by at a time, where there is room.
pub const HEAP_GROWTH: u32 = 0x100_0000;

/// A block of the process heap (HeapAlloc, malloc), `size` bytes. The heap
/// grows when it is full, as a Windows heap does: OTW's fixed heap ranges
/// (120 MiB, and 256 MiB more in a 64-bit process) cannot hold both blocks
/// Firefox's updater asks for to patch xul.dll, 172 and 174 MiB (#157), nor
/// a 32-bit process's what GCC's cc1 takes to read `<windows.h>` ("out of
/// memory allocating 8392703 bytes", #2963). The new memory is a committed
/// reservation from the pool, given to the heap.
pub fn heap_alloc(ctx: &ApiContext, memory: &mut dyn GuestMemory, size: u32) -> Option<u32> {
    if let Some(block) = ctx.shared.borrow_mut().heap.alloc(size) {
        return Some(block);
    }
    // The heap rounds sizes up to 16 bytes.
    let needed = size.max(1).checked_add(15)? & !15;
    let needed = needed.checked_add(GRANULARITY - 1)? & !(GRANULARITY - 1);
    let protect = if ctx.shared.borrow().vmem.executable_heap { 0x40 } else { 0x04 };
    let mut grow = |length: u32| alloc(ctx, memory, 0, length, MEM_RESERVE | MEM_COMMIT, protect).ok().map(|base| (base, length));
    // (Where a 32-bit process's address space has no whole step left, as
    // much as the block takes.)
    let (base, length) = grow(needed.max(HEAP_GROWTH)).or_else(|| if needed < HEAP_GROWTH { grow(needed) } else { None })?;
    if std::env::var_os("OTW_TRACE_VMEM").is_some() {
        eprintln!("[vmem] heap full for {size:#x} bytes: grown by {length:#x} at {base:#x}");
    }
    let shared = ctx.shared.borrow_mut();
    shared.heap.add_range(base, length);
    shared.heap.alloc(size)
}

pub fn free(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32, size: u32, kind: u32) -> Result<(), u32> {
    // A view is neither decommitted nor released (#1378).
    if let Some(error) = views::free(ctx, address) {
        return Err(error);
    }
    if let Some(done) = placeholders::free(ctx, memory, u64::from(address), u64::from(size), kind) {
        return done;
    }
    if kind & MEM_DECOMMIT != 0 && crate::win32::ipc::in_reserved_view(ctx, address) {
        // Decommitted pages of a reserved section's view read as zeros
        // when committed again.
        let start = address & !(PAGE - 1);
        let end = (address as u64 + size.max(1) as u64 + PAGE as u64 - 1) & !(PAGE as u64 - 1);
        if end > 1 << 32 {
            return Err(87);
        }
        let _ = memory.zero_pages_at(u64::from(start), (end - start as u64) as usize);
        return Ok(());
    }
    let mut shared = ctx.shared.borrow_mut();
    let Some((base, region)) = find(&shared.vmem, address) else {
        return Err(487);
    };
    if kind & MEM_RELEASE != 0 {
        if base != address || size != 0 {
            return Err(87);
        }
        let length = region.size;
        shared.vmem.regions.remove(&base);
        shared.vmem.holds.forget(u64::from(base));
        drop(shared);
        guard::forget(ctx, memory, u64::from(base), u64::from(base) + u64::from(length));
        crate::win32::reset::forget(ctx, u64::from(base), u64::from(base) + u64::from(length));
        memory.unmap(base, length);
        return Ok(());
    }
    if kind & MEM_DECOMMIT != 0 {
        let end = if size == 0 { base + region.size } else { (address as u64 + size as u64 + PAGE as u64 - 1) as u32 & !(PAGE - 1) };
        let start = address & !(PAGE - 1);
        let first = ((start - base) / PAGE) as usize;
        let last = (((end.min(base + region.size)) - base) / PAGE) as usize;
        let region = shared.vmem.regions.get_mut(&base).expect("found region");
        // Only the pages committed read as zeros again, a run at a time:
        // a region of gigabytes decommitted whole (a JIT's or GC's heap)
        // makes no buffer that big, nor brings in pages never used (#348).
        // Their host memory goes back to the host (#2208), not written.
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for (index, page) in region.pages[first..last].iter_mut().enumerate() {
            if *page != 0 {
                match runs.last_mut() {
                    Some((_, end)) if *end == index => *end += 1,
                    _ => runs.push((index, index + 1)),
                }
            }
            *page = 0;
        }
        drop(shared);
        guard::forget(ctx, memory, u64::from(start), u64::from(start) + (last - first) as u64 * u64::from(PAGE));
        crate::win32::reset::forget(ctx, u64::from(start), u64::from(start) + (last - first) as u64 * u64::from(PAGE));
        // (Charged no longer, where the commit charge is counted: #2341.)
        for (from, to) in runs {
            let _ = memory.decommit_pages_at(u64::from(start + from as u32 * PAGE), (to - from) * PAGE as usize);
        }
        return Ok(());
    }
    Err(87)
}

/// VirtualProtect: the old protection of the first page, or why not. A
/// view takes the protections Windows lets it have (#1378: `views`); the
/// rest of memory any.
pub fn virtual_protect(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32, size: u32, new: u32) -> Result<u32, views::Refused> {
    if placeholders::contains(ctx, u64::from(address)) {
        return Err(views::Refused { error: 487, status: None });
    }
    let old = match views::protect(ctx, memory, address, size, new) {
        Some(Err(refusal)) => return Err(refusal),
        // (The ranges too: they say whether code may run there.)
        Some(Ok(old)) => {
            let first = address & !(PAGE - 1);
            let end = (address as u64 + size.max(1) as u64).next_multiple_of(PAGE as u64).min(u32::MAX as u64) as u32;
            set_range(&mut ctx.shared.borrow_mut().vmem.ranges, first, end, Some(new));
            memory.protection_changed(first as u64, (end - first) as u64);
            old
        }
        None => protect(ctx, memory, address, size, new).unwrap_or(0x40),
    };
    // (Offered pages are the program's again, #2384.)
    crate::win32::discard::protected(ctx, memory, u64::from(address), u64::from(address) + u64::from(size.max(1)), new);
    Ok(old)
}

/// Whether the view `address` is in shows a file (not the paging file).
pub fn shows_file(ctx: &ApiContext, address: u64) -> bool {
    match u32::try_from(address) {
        Ok(low) => views::shows_file(ctx, low),
        // (Views above 4 GiB are all of files, #2525.)
        Err(_) => high_views::base_of(ctx, address).is_some(),
    }
}

/// Whether `address` is in memory VirtualAlloc gave (no view, no image).
pub fn is_allocated(ctx: &ApiContext, address: u64) -> bool {
    let low = u32::try_from(address).ok();
    owns_high(ctx, address) || low.is_some_and(|low| find(&ctx.shared.borrow().vmem, low).is_some() && !views::contains(ctx, low))
}

/// VirtualProtect: the old protection of the first page.
pub fn protect(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32, size: u32, protect: u32) -> Option<u32> {
    let first = address & !(PAGE - 1);
    let end = ((address as u64 + size.max(1) as u64 + PAGE as u64 - 1) & !(PAGE as u64 - 1)).min(u32::MAX as u64) as u32;
    let old = protect_pages(ctx, memory, address, first, end, protect);
    memory.protection_changed(first as u64, (end - first) as u64);
    guard::mark(ctx, memory, u64::from(first), u64::from(end), protect);
    old
}

fn protect_pages(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32, first: u32, end: u32, protect: u32) -> Option<u32> {
    if find(&ctx.shared.borrow().vmem, address).is_none() {
        let image = ctx.modules.borrow().iter().find(|m| first >= m.image_base && first < m.image_base.saturating_add(m.size)).map(|m| (m.image_base, m.image_base.saturating_add(m.size)));
        let Some((image_base, image_end)) = image else {
            // Heap memory or OTW's own code and data.
            let mut shared = ctx.shared.borrow_mut();
            let default = mapped_protect(&shared, first);
            let old = range_at(&shared.vmem.ranges, first).unwrap_or(default);
            set_range(&mut shared.vmem.ranges, first, end, Some(protect));
            return Some(old);
        };
        // A loaded image: its pages start with their sections' protection;
        // their rights follow the new one (#1433). A writable protection
        // is copy-on-write there, PAGE_READWRITE only where written
        // (#1448); the old one is what VirtualQuery said of the first page.
        let old = image_protection(ctx, memory, first)?;
        let kept = images::copy_on_write(protect);
        for page in (first..end).step_by(PAGE as usize) {
            images::note_writable(ctx, memory, page, kept);
            ctx.shared.borrow_mut().vmem.image_pages.insert(page, kept);
        }
        // At both of its addresses where the program runs at its base
        // above 4 GiB too (#129, #1449): the same pages.
        let stop = end.min(image_end);
        let high = images::high_base(memory, image_base);
        images::set_access(memory, image_base, high, first, stop - first, images::access_of(protect));
        if let Some(high) = high {
            memory.protection_changed(high + u64::from(first - image_base), u64::from(stop - first));
        }
        return Some(old);
    }
    let mut shared = ctx.shared.borrow_mut();
    let (base, region) = find(&shared.vmem, address)?;
    let start = (first - base) / PAGE;
    let end = (end - base).min(region.size) / PAGE;
    let old = region.pages.get(start as usize).copied().filter(|&p| p != 0).unwrap_or(region.protect);
    let region = shared.vmem.regions.get_mut(&base)?;
    for page in &mut region.pages[start as usize..end as usize] {
        *page = protect;
    }
    Some(old)
}

/// The protection a page of a loaded image is kept with: as changed by
/// `VirtualProtect`, otherwise its sections' (read-only for the headers;
/// `images::page_protection`); a writable one copy-on-write.
fn image_kept_protection(ctx: &ApiContext, memory: &mut dyn GuestMemory, page: u32) -> Option<u32> {
    if let Some(&protect) = ctx.shared.borrow().vmem.image_pages.get(&page) {
        return Some(protect);
    }
    let base = ctx.modules.borrow().iter().find(|m| page >= m.image_base && page < m.image_base + m.size)?.image_base;
    let sections = images::sections(memory, base)?;
    Some(images::page_protection(&sections, page - base))
}

/// Whether `address` is in memory the program has that is no image's: a
/// VirtualAlloc'd region, a view of a section that is not an image's, or
/// the heap (where a 32-bit dispatch with DEP on takes no frame handler,
/// `seh32::takes_handler`). Not OTW's own code and data, the stacks, the
/// images.
pub fn program_data(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32) -> bool {
    if views::query(ctx, memory, address).is_some_and(|values| values[6] != MEM_IMAGE) {
        return true;
    }
    if ctx.shared.try_borrow().is_ok_and(|shared| find(&shared.vmem, address).is_some()) {
        return true;
    }
    use crate::kernel::memory::{HEAP_BASE, HEAP_SIZE};
    (HEAP_BASE..HEAP_BASE + HEAP_SIZE).contains(&address)
}

/// The protection VirtualQuery says a page of a loaded image has: the one
/// it is kept with, a copy-on-write page written PAGE_READWRITE
/// (PAGE_EXECUTE_READWRITE), as on Windows (#1448).
fn image_protection(ctx: &ApiContext, memory: &mut dyn GuestMemory, page: u32) -> Option<u32> {
    let kept = image_kept_protection(ctx, memory, page)?;
    Some(images::seen(ctx, memory, page, kept))
}

/// MEMORY_BASIC_INFORMATION values for the page `page` of a loaded image
/// (None: no image's): from the page, the run of pages VirtualQuery says
/// the same of (#1448: as on Windows, a written page among copy-on-write
/// ones is a region of its own), AllocationProtect
/// PAGE_EXECUTE_WRITECOPY, MEM_IMAGE.
pub(crate) fn image_query(ctx: &ApiContext, memory: &mut dyn GuestMemory, page: u32) -> Option<[u32; 7]> {
    let (base, size) = ctx.modules.borrow().iter().find(|m| page >= m.image_base && page < m.image_base + m.size).map(|m| (m.image_base, m.size))?;
    let (protect, length) = images::run(ctx, memory, base, size, page).unwrap_or((0x40, PAGE));
    Some([page, base, 0x80, length, MEM_COMMIT, protect, MEM_IMAGE])
}

/// MEMORY_BASIC_INFORMATION values for an address in the high view of a
/// program mapped at its base above 4 GiB as well as low (#129, #1449):
/// as `image_query` says of the low one, at the high addresses, where
/// Windows has the image. None for any other address.
pub fn image_query_high(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64) -> Option<[u64; 7]> {
    if address <= u64::from(u32::MAX) {
        return None;
    }
    let at = images::image_at(ctx, memory, address)?;
    let shift = at.high? - u64::from(at.base);
    let values = image_query(ctx, memory, at.low & !(PAGE - 1))?;
    let mut wide = values.map(u64::from);
    wide[0] += shift;
    wide[1] += shift;
    Some(wide)
}

/// MEMORY_BASIC_INFORMATION values for an address: base, allocation base,
/// allocation protection, size, state, protection, type.
pub fn query(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32) -> [u32; 7] {
    let page = address & !(PAGE - 1);
    // A view of a section: as mapped (#1378).
    if let Some(values) = views::query(ctx, memory, address) {
        return values;
    }
    {
        let shared = ctx.shared.borrow();
        if let Some((base, region)) = find(&shared.vmem, address) {
            let index = ((page - base) / PAGE) as usize;
            let state = region.pages[index];
            let run = region.pages[index..].iter().take_while(|&&p| p == state).count() as u32;
            return [
                page,
                base,
                region.protect,
                run * PAGE,
                if state == 0 { MEM_RESERVE } else { MEM_COMMIT },
                state,
                MEM_PRIVATE,
            ];
        }
    }
    // A thread's stack, as Windows lays it out (the .NET runtime looks for
    // its guard page).
    if let Some(values) = stack_query(ctx, memory, page) {
        return values;
    }
    // Other mappings (images, stacks, the heap) are committed; the rest
    // is free up to the next mapping.
    let mapped = memory.mapped();
    if let Some(&(begin, end)) = mapped.iter().find(|&&(b, e)| page as u64 >= b && page as u64 <= e) {
        if let Some(values) = image_query(ctx, memory, page) {
            return values;
        }
        return mapped_query(ctx, page, begin, end);
    }
    let next = mapped.iter().map(|&(b, _)| b).filter(|&b| b > page as u64).min().unwrap_or(0x8000_0000).max(page as u64 + PAGE as u64);
    [page, 0, 0, (next - page as u64).min(u32::MAX as u64) as u32 & !(PAGE - 1), MEM_FREE, 1, 0]
}

fn mapped_query(ctx: &ApiContext, page: u32, begin: u64, last: u64) -> [u32; 7] {
    use crate::kernel::memory::{HEAP64_EXTRA_BASE, HEAP64_EXTRA_SIZE, HEAP_BASE, HEAP_SIZE};
    let shared = ctx.shared.borrow();
    let x64 = shared.x64;
    let alloc_protect = mapped_protect(&shared, page);
    let mut alloc_base = begin.min(u64::from(page)) as u32;
    let mut span_end = (last + 1).min(1 << 32);
    if let Some((start, end)) = heap_span(page, x64) {
        alloc_base = alloc_base.max(start);
        span_end = span_end.min(u64::from(end));
    } else {
        for (start, end) in [(HEAP_BASE, HEAP_BASE + HEAP_SIZE)]
            .into_iter()
            .chain(x64.then_some((HEAP64_EXTRA_BASE, HEAP64_EXTRA_BASE + HEAP64_EXTRA_SIZE)))
        {
            if end <= page {
                alloc_base = alloc_base.max(end);
            } else if start > page {
                span_end = span_end.min(u64::from(start));
            }
        }
    }
    for m in ctx.modules.borrow().iter() {
        let m_end = (u64::from(m.image_base) + u64::from(m.size)).next_multiple_of(u64::from(PAGE));
        if m_end <= u64::from(page) {
            alloc_base = alloc_base.max(m_end as u32);
        } else if m.image_base > page {
            span_end = span_end.min(u64::from(m.image_base));
        }
    }
    if let Some((&r_base, region)) = shared.vmem.regions.range(..=page).next_back() {
        let r_end = u64::from(r_base) + u64::from(region.size);
        if r_end <= u64::from(page) {
            alloc_base = alloc_base.max(r_end as u32);
        }
    }
    if let Some((&r_base, _)) = shared.vmem.regions.range(page + 1..).next() {
        span_end = span_end.min(u64::from(r_base));
    }
    let (protect, length) = mapped_run(&shared.vmem.ranges, page, span_end, alloc_protect);
    [page, alloc_base, alloc_protect, length, MEM_COMMIT, protect, MEM_PRIVATE]
}

/// How far above a thread's stack limit its guard page is shown.
const STACK_RESERVED: u32 = 0x1_0000;
const PAGE_GUARD: u32 = 0x100;

/// MEMORY_BASIC_INFORMATION values for a page of a thread's stack
/// (bounds from its TEB): reserved at the bottom, a guard page, committed
/// above it, as on Windows, where the stack grows into the guard page.
/// OTW maps a stack whole; this is how it is described.
fn stack_query(ctx: &ApiContext, memory: &mut dyn GuestMemory, page: u32) -> Option<[u32; 7]> {
    let (limit, base) = thread_stack(ctx, memory, page)?;
    Some(stack_region(limit, base, page))
}

/// The stack [StackLimit, StackBase) of a thread of the process (bounds
/// from its TEB) that `address` is in.
fn thread_stack(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32) -> Option<(u32, u32)> {
    // NT_TIB's StackBase and StackLimit: pointer-sized, after ExceptionList.
    let width = memory.ptr_size();
    let mut tebs: Vec<u32> = ctx.shared.borrow().sync.tebs.values().copied().collect();
    tebs.push(memory.current_tib());
    tebs.into_iter().filter(|&teb| teb != 0).find_map(|teb| {
        let base = memory.read_u32(teb + width)?;
        let limit = memory.read_u32(teb + 2 * width)?;
        (limit < base && address >= limit && address < base).then_some((limit, base))
    })
}

/// The region of a stack [limit, base) that `page` is in (see
/// `stack_query`).
fn stack_region(limit: u32, base: u32, page: u32) -> [u32; 7] {
    // A region ends on a page boundary. A 64-bit process's first thread
    // has its first RSP, not page-aligned, as StackBase (0x1fff00): the
    // region of its top page ended there, and the next query, at that
    // end, was in the same page and got the same answer. Firefox, walking
    // regions from base + size to find room near a module, went round
    // that page for good, before its first output (#231).
    let base = base.checked_next_multiple_of(PAGE).unwrap_or(base & !(PAGE - 1));
    let guard = limit + STACK_RESERVED;
    if guard + 2 * PAGE > base {
        // Too small to have the parts: committed whole.
        return [page, limit, 0x04, base - page, MEM_COMMIT, 0x04, MEM_PRIVATE];
    }
    if page < guard {
        [page, limit, 0x04, guard - page, MEM_RESERVE, 0, MEM_PRIVATE]
    } else if page == guard {
        [page, limit, 0x04, PAGE, MEM_COMMIT, 0x04 | PAGE_GUARD, MEM_PRIVATE]
    } else {
        [page, limit, 0x04, base - page, MEM_COMMIT, 0x04, MEM_PRIVATE]
    }
}

/// Whether an address is inside one of these reservations.
pub fn owns(ctx: &ApiContext, address: u32) -> bool {
    find(&ctx.shared.borrow().vmem, address).is_some()
}

/// Whether `address` is in a reservation above 4 GiB.
pub fn owns_high(ctx: &ApiContext, address: u64) -> bool {
    find_high(&ctx.shared.borrow().vmem, address).is_some()
}

fn find_high(state: &State, address: u64) -> Option<u64> {
    let (&base, region) = state.high.range(..=address).next_back()?;
    (address < base + region.size).then_some(base)
}

/// The first of the 4 GiB slots from `slot` on where `size` bytes, placed
/// anywhere in it, stay clear of `taken` ([start, end), under 4 GiB of it).
fn slot_past(slot: u64, size: u64, taken: Option<(u64, u64)>) -> u64 {
    match taken {
        Some((start, end)) if slot << 32 < end && start < ((slot + 1) << 32) + size => (end >> 32) + 1,
        _ => slot,
    }
}

/// Reserve (and maybe commit) `size` bytes above 4 GiB, at `address` when
/// one is asked for (rounded down to 64 KiB, the region then covering the
/// pages asked for, as on Windows: `va1995-windows-x64.txt`).
pub fn reserve_high(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64, size: u64, kind: u32, protect: u32) -> Result<u64, u32> {
    if let Some(error) = crate::win32::smallapi::write_watch_refused(kind, true) {
        return Err(error);
    }
    let offset = address & (GRANULARITY as u64 - 1);
    let size = (offset + size + PAGE as u64 - 1) & !(PAGE as u64 - 1);
    let (base, alias) = if address != 0 {
        let base = address - offset;
        let taken = {
            let shared = ctx.shared.borrow();
            shared.vmem.high.range(..base + size).next_back().is_some_and(|(&b, r)| b + r.size > base)
        };
        // (Or something else OTW mapped there: a high image view.)
        if base < HIGH_THRESHOLD || taken || memory.mapped().iter().any(|&(begin, last)| begin < base + size && last >= base) {
            return Err(487);
        }
        let low = base as u32;
        (base, (low != 0 && memory.map_exact(low, ALIAS_SIZE)).then_some(low))
    } else {
        // The window on 64 KiB, so the reservation is (as every one is).
        let alias = memory.map_region(crate::kernel::memory::SEPARATE_BASE, ALIAS_SIZE).and_then(|at| {
            if at % GRANULARITY == 0 {
                return Some(at);
            }
            memory.unmap(at, ALIAS_SIZE);
            let aligned = at.checked_add(GRANULARITY - 1)? & !(GRANULARITY - 1);
            memory.map_exact(aligned, ALIAS_SIZE).then_some(aligned)
        });
        // Never on the program, which has the address it was linked at up
        // there from the start (#2652).
        let program = images::high_base(memory, ctx.image_base).map(|high| (high, high + (1 << 32)));
        let mut shared = ctx.shared.borrow_mut();
        let slot = slot_past(shared.vmem.next_slot.max(1), size, program);
        shared.vmem.next_slot = slot + (size >> 32) + 2;
        ((slot << 32) | alias.unwrap_or(0) as u64, alias)
    };
    if base + size > 1 << 47 {
        return Err(8);
    }
    {
        // Later automatic placements go past this one.
        let mut shared = ctx.shared.borrow_mut();
        shared.vmem.next_slot = shared.vmem.next_slot.max(((base + size) >> 32) + 1);
    }
    ctx.shared.borrow_mut().vmem.high.insert(base, HighRegion { alias, ..HighRegion::reserved(size, protect) });
    if kind & MEM_COMMIT != 0 {
        commit_high(ctx, memory, base, size)?;
    }
    Ok(base)
}

/// Commit pages of a high reservation: map the parts not yet mapped.
pub fn commit_high(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64, size: u64) -> Result<u64, u32> {
    let page = PAGE as u64;
    let start = address & !(page - 1);
    let end = (address + size.max(1) + page - 1) & !(page - 1);
    let (base, alias, gaps) = {
        let shared = ctx.shared.borrow();
        let base = find_high(&shared.vmem, address).ok_or(487u32)?;
        let region = &shared.vmem.high[&base];
        // (A placeholder is replaced, not committed in, #2801.)
        if end > base + region.size || placeholders::is_in(&shared.vmem, address) {
            return Err(487);
        }
        // The uncommitted stretches of [start, end).
        let mut gaps = Vec::new();
        let mut cursor = start;
        for (&chunk, &length) in region.chunks.range(..end) {
            let chunk_end = chunk + length;
            if chunk_end <= cursor {
                continue;
            }
            if chunk > cursor {
                gaps.push((cursor, chunk));
            }
            cursor = cursor.max(chunk_end);
        }
        if cursor < end {
            gaps.push((cursor, end));
        }
        (base, region.alias, gaps)
    };
    let alias_end = base + ALIAS_SIZE as u64;
    for (mut from, to) in gaps {
        // Split where the mirrored window ends.
        let mut pieces = Vec::new();
        if alias.is_some() && from < alias_end && to > alias_end {
            pieces.push((from, alias_end));
            from = alias_end;
        }
        pieces.push((from, to));
        for (from, to) in pieces {
            let mut low = alias.filter(|_| to <= alias_end).map(|low| low + (from - base) as u32);
            let mut extra = 0;
            if low.is_none() {
                // Past the window: mirrored at its own low half too where
                // that is free, so a pointer to it cut to 32 bits still
                // finds it (CoreCLR's GC heap is 256 GiB above 4 GiB; the
                // strings ILSpy hands to MessageBoxW or CompareStringEx are
                // anywhere in it, #1995). Up to EXTRA_ALIAS_LIMIT bytes, so
                // the low space keeps room for the rest.
                let length = to - from;
                let at = from as u32;
                let room = ctx.shared.borrow().vmem.extra_alias + length <= EXTRA_ALIAS_LIMIT;
                if room && at >= 0x1_0000 && u64::from(at) + length <= 1 << 32 && memory.map_exact(at, length as u32) {
                    low = Some(at);
                    extra = length;
                }
            }
            if !memory.map_shared(from, to - from, low) {
                if extra != 0 {
                    memory.unmap(from as u32, extra as u32);
                }
                return Err(8);
            }
            let mut shared = ctx.shared.borrow_mut();
            shared.vmem.extra_alias += extra;
            let region = shared.vmem.high.get_mut(&base).expect("region");
            region.chunks.insert(from, to - from);
            if extra != 0 {
                region.mirrored.insert(from);
            }
        }
    }
    high_pieces::recommit(ctx, memory, base, start, end)?;
    Ok(start)
}

/// Release a high reservation.
pub fn release_high(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64) -> Result<(), u32> {
    let region = ctx.shared.borrow_mut().vmem.high.remove(&address).ok_or(487u32)?;
    // (The low halves mirrored past the window go with the pieces.)
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.vmem.extra_alias -= region.mirrored.iter().filter_map(|piece| region.chunks.get(piece)).sum::<u64>();
        shared.vmem.holds.forget(address);
    }
    guard::forget(ctx, memory, address, address + region.size);
    crate::win32::reset::forget(ctx, address, address + region.size);
    for (&chunk, &length) in &region.chunks {
        memory.unmap_shared(chunk);
        if let Some(low) = region.alias.filter(|_| chunk + length <= address + ALIAS_SIZE as u64) {
            // Refill the hole so the window can be unmapped whole.
            memory.map_exact(low + (chunk - address) as u32, length as u32);
        }
    }
    if let Some(low) = region.alias {
        memory.unmap(low, ALIAS_SIZE);
    }
    Ok(())
}

/// MEMORY_BASIC_INFORMATION values for an address in a high reservation:
/// base, allocation base, allocation protection, size, state, protection,
/// type.
pub fn query_high(ctx: &ApiContext, address: u64) -> Option<[u64; 7]> {
    let shared = ctx.shared.borrow();
    let base = find_high(&shared.vmem, address)?;
    let region = &shared.vmem.high[&base];
    let page = address & !(PAGE as u64 - 1);
    if shared.vmem.high_views.contains(&base) {
        // (A view: committed whole, #2525.)
        return Some([page, base, u64::from(region.protect), base + region.size - page, MEM_COMMIT as u64, u64::from(region.protect), views::MEM_MAPPED as u64]);
    }
    let (size, state, protect) = match region.run_at(base, page) {
        // (Adjacent pieces form one committed run, up to where one was
        // decommitted.)
        (end, true) => {
            // Guard pages (#2073) are a run of their own.
            let guard = shared.vmem.guards.contains(&page);
            let other = if guard {
                (page..end).step_by(PAGE as usize).find(|p| !shared.vmem.guards.contains(p))
            } else {
                shared.vmem.guards.range(page..end).next().copied()
            };
            (other.unwrap_or(end) - page, MEM_COMMIT, if guard { 4 | guard::PAGE_GUARD as u64 } else { 4 })
        }
        (next, false) => (next - page, MEM_RESERVE, 0),
    };
    Some([page, base, u64::from(region.protect), size, state as u64, protect, MEM_PRIVATE as u64])
}

/// The end of a 64-bit process's user space (exclusive): VirtualQuery and
/// VirtualAlloc at or past it fail with ERROR_INVALID_PARAMETER, and the
/// last free run ends there (`va1995-windows-x64.txt`, #1995).
pub const USER_END64: u64 = 0x7FFF_FFFF_0000;

/// MEMORY_BASIC_INFORMATION values for a free address above 4 GiB that
/// is in no reservation or image: MEM_FREE, PAGE_NOACCESS, no allocation
/// base, up to the next thing there (a high reservation, a mapping) or the
/// end of user space, as Windows answers (#1995). None at or below 4 GiB
/// or past the end.
pub fn free_query_high(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64) -> Option<[u64; 7]> {
    if address <= u64::from(u32::MAX) || address >= USER_END64 {
        return None;
    }
    let page = address & !(PAGE as u64 - 1);
    if find_high(&ctx.shared.borrow().vmem, page).is_some() {
        return None;
    }
    let reserved = ctx.shared.borrow().vmem.high.range(page..).next().map(|(&base, _)| base);
    let ranges = memory.mapped();
    // Something OTW mapped there that is not described here: not free.
    if ranges.iter().any(|&(begin, last)| (begin..=last).contains(&page)) {
        return None;
    }
    let mapped = ranges.into_iter().map(|(begin, _)| begin).filter(|&begin| begin > page).min();
    let next = [reserved, mapped].into_iter().flatten().fold(USER_END64, u64::min);
    Some([page, 0, 0, next - page, MEM_FREE as u64, 1, 0])
}

/// MEMORY_BASIC_INFORMATION values for a free address of a 64-bit process
/// at or below 4 GiB, up to the next thing wherever it is: the last free
/// run there goes on above 4 GiB (#2210). In 32 bits its size was cut to
/// 0xFFFFF000 and then widened as a negative number: the MSYS2 runtime's
/// walk of its own memory (`/proc/self/maps`, which grep reads as it
/// starts) went one page back from it and on to it again, until its
/// buffer was too big. None for an address in use or a 32-bit process.
pub fn free_query_low(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64) -> Option<[u64; 7]> {
    let low = u32::try_from(address).ok().filter(|_| memory.ptr_size() == 8)?;
    if query(ctx, memory, low)[4] != MEM_FREE {
        return None;
    }
    let page = low & !(PAGE - 1);
    let mapped = memory.mapped().into_iter().map(|(begin, _)| begin).filter(|&begin| begin > u64::from(page)).min();
    let shared = ctx.shared.borrow();
    let region = shared.vmem.regions.range(page..).next().map(|(&base, _)| u64::from(base));
    let reserved = shared.vmem.high.keys().next().copied();
    let next = [mapped, region, reserved].into_iter().flatten().fold(USER_END64, u64::min);
    let page = u64::from(page);
    Some([page, 0, 0, next - page, MEM_FREE as u64, 1, 0])
}

/// A page of the process's working set: its address, its protection
/// (`PAGE_*`, 0 when not asked for) and whether it is shared (an image's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkingPage {
    pub page: u64,
    pub protect: u32,
    pub shared: bool,
}

/// What the working set is made of, apart from the reservations in `State`.
pub struct Layout<'a> {
    /// Loaded images: base and size.
    pub images: &'a [(u32, u32)],
    /// The heap's blocks in use: address and size.
    pub heap_blocks: &'a [(u32, u32)],
    /// The ranges the heap's blocks come from: their memory counts only
    /// where blocks are.
    pub heap_ranges: &'a [(u32, u32)],
    /// Everything mapped for the process (start, last byte).
    pub mapped: &'a [(u64, u64)],
}

/// The pages a process uses (OTW keeps everything resident: its working
/// set is all it uses): its images' pages (shared), the committed pages of
/// its reservations, the heap's pages holding blocks, and the rest of
/// what is mapped for it (stacks, thread blocks). By address.
fn working_pages(state: &State, layout: &Layout) -> BTreeMap<u64, WorkingPage> {
    let page_size = PAGE as u64;
    let mut pages = BTreeMap::new();
    let add = |pages: &mut BTreeMap<u64, WorkingPage>, page: u64, protect: u32, shared: bool| {
        pages.entry(page).or_insert(WorkingPage { page, protect, shared });
    };
    for (&base, region) in &state.regions {
        for (index, &protect) in region.pages.iter().enumerate() {
            if protect != 0 {
                add(&mut pages, base as u64 + index as u64 * page_size, protect, false);
            }
        }
    }
    for region in state.high.values() {
        for (start, end) in region.committed() {
            for page in (start..end).step_by(PAGE as usize) {
                add(&mut pages, page, 0x04, false);
            }
        }
    }
    for &(base, size) in layout.images {
        for page in (base as u64..base as u64 + size as u64).step_by(PAGE as usize) {
            add(&mut pages, page, 0, true);
        }
    }
    for &(block, size) in layout.heap_blocks {
        let first = block as u64 & !(page_size - 1);
        for page in (first..block as u64 + size.max(1) as u64).step_by(PAGE as usize) {
            add(&mut pages, page, 0x04, false);
        }
    }
    // The rest of the mapped memory, outside reservations, images and the
    // heap's ranges.
    let mut skip: Vec<(u64, u64)> = state.regions.iter().map(|(&b, r)| (b as u64, b as u64 + r.size as u64)).collect();
    skip.extend(state.high.iter().map(|(&b, r)| (b, b + r.size)));
    // A high reservation's low mirror is the same memory.
    skip.extend(state.high.values().filter_map(|r| r.alias).map(|a| (a as u64, a as u64 + ALIAS_SIZE as u64)));
    skip.extend(layout.images.iter().map(|&(b, s)| (b as u64, b as u64 + s as u64)));
    skip.extend(layout.heap_ranges.iter().map(|&(b, s)| (b as u64, b as u64 + s as u64)));
    for &(start, last) in layout.mapped {
        let mut page = start & !(page_size - 1);
        while page <= last {
            match skip.iter().find(|&&(b, e)| page >= b && page < e) {
                Some(&(_, end)) => page = (end + page_size - 1) & !(page_size - 1),
                None => {
                    add(&mut pages, page, 0x04, false);
                    page += page_size;
                }
            }
        }
    }
    pages
}

/// The process's working set, by address; with `protections`, each page's
/// protection (asking images' section headers).
pub fn working_set(ctx: &ApiContext, memory: &mut dyn GuestMemory, protections: bool) -> Vec<WorkingPage> {
    use crate::kernel::memory::{HEAP64_EXTRA_BASE, HEAP64_EXTRA_SIZE, HEAP_BASE, HEAP_SIZE};
    let images = loaded_images(ctx, memory);
    let mapped = memory.mapped();
    let pages = {
        let shared = ctx.shared.borrow();
        let heap_blocks = shared.heap.blocks();
        let mut heap_ranges = vec![(HEAP_BASE, HEAP_SIZE)];
        if shared.x64 {
            heap_ranges.push((HEAP64_EXTRA_BASE, HEAP64_EXTRA_SIZE));
        }
        let layout = Layout { images: &images, heap_blocks: &heap_blocks, heap_ranges: &heap_ranges, mapped: &mapped };
        working_pages(&shared.vmem, &layout)
    };
    let mut pages: Vec<WorkingPage> = pages.into_values().collect();
    if protections {
        for page in pages.iter_mut().filter(|p| p.shared) {
            page.protect = image_protection(ctx, memory, page.page as u32).unwrap_or(0x02);
        }
    }
    pages
}

/// How many pages the working set has, and how many of them are private:
/// what `working_pages` lists, counted by ranges rather than page by page
/// (GetProcessMemoryInfo, which Firefox asks for often: listing hundreds
/// of thousands of pages held the process's lock for a tenth of a second
/// each time, and the desktop waited).
fn working_counts(state: &State, layout: &Layout) -> (u64, u64) {
    let page = PAGE as u64;
    let up = |v: u64| (v + page - 1) & !(page - 1);
    // Ranges are [start, end) on page boundaries, as `working_pages` takes
    // pages: the first of a range is its start (page aligned there), and
    // `count` pages follow.
    let span = |start: u64, bytes: u64| (start, start + up(bytes.max(1)));
    // The reservations' committed pages (private, and first: a page there
    // is private whatever else holds it).
    let mut reserved: Vec<(u64, u64)> = Vec::new();
    for (&base, region) in &state.regions {
        let mut run: Option<u64> = None;
        for (index, &protect) in region.pages.iter().enumerate().chain(core::iter::once((region.pages.len(), &0))) {
            let at = base as u64 + index as u64 * page;
            match (protect != 0, run) {
                (true, None) => run = Some(at),
                (false, Some(start)) => {
                    reserved.push((start, at));
                    run = None;
                }
                _ => {}
            }
        }
    }
    for region in state.high.values() {
        reserved.extend(region.committed().into_iter().map(|(start, end)| span(start, end - start)));
    }
    let images: Vec<(u64, u64)> = layout.images.iter().filter(|(_, size)| *size > 0).map(|&(base, size)| span(base as u64, size as u64)).collect();
    // The heap's blocks and the rest of what is mapped (private, after the
    // images).
    let mut rest: Vec<(u64, u64)> = layout
        .heap_blocks
        .iter()
        .map(|&(block, size)| (block as u64 & !(page - 1), up(block as u64 + size.max(1) as u64)))
        .collect();
    let mut skip: Vec<(u64, u64)> = state.regions.iter().map(|(&b, r)| (b as u64, b as u64 + r.size as u64)).collect();
    skip.extend(state.high.iter().map(|(&b, r)| (b, b + r.size)));
    skip.extend(state.high.values().filter_map(|r| r.alias).map(|a| (a as u64, a as u64 + ALIAS_SIZE as u64)));
    skip.extend(layout.images.iter().map(|&(b, s)| (b as u64, b as u64 + s as u64)));
    skip.extend(layout.heap_ranges.iter().map(|&(b, s)| (b as u64, b as u64 + s as u64)));
    // A page is skipped when it starts inside a skipped range.
    let skip = merge(skip.into_iter().map(|(b, e)| (up(b), up(e))).collect());
    for &(start, last) in layout.mapped {
        let (mut from, end) = (start & !(page - 1), (last & !(page - 1)) + page);
        let first = from;
        for &(b, e) in skip.iter().filter(|&&(b, e)| e > first && b < end) {
            if b > from {
                rest.push((from, b));
            }
            from = from.max(e);
        }
        if from < end {
            rest.push((from, end));
        }
    }
    let size = |ranges: Vec<(u64, u64)>| merge(ranges).iter().map(|(b, e)| e - b).sum::<u64>() / page;
    let reserved_pages = size(reserved.clone());
    let with_images = size(reserved.iter().chain(&images).copied().collect());
    let all = size(reserved.into_iter().chain(images).chain(rest).collect());
    // Shared: an image's pages no reservation has.
    let shared = with_images - reserved_pages;
    (all, all - shared)
}

/// Ranges [start, end) sorted and joined where they touch or overlap.
fn merge(mut ranges: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    ranges.retain(|(b, e)| e > b);
    ranges.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::with_capacity(ranges.len());
    for (b, e) in ranges {
        match merged.last_mut() {
            Some(last) if b <= last.1 => last.1 = last.1.max(e),
            _ => merged.push((b, e)),
        }
    }
    merged
}

/// The working set's size and private part in bytes (GetProcessMemoryInfo).
pub fn working_set_size(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> (u64, u64) {
    use crate::kernel::memory::{HEAP64_EXTRA_BASE, HEAP64_EXTRA_SIZE, HEAP_BASE, HEAP_SIZE};
    let images = loaded_images(ctx, memory);
    let mapped = memory.mapped();
    let shared = ctx.shared.borrow();
    let heap_blocks = shared.heap.blocks();
    let mut heap_ranges = vec![(HEAP_BASE, HEAP_SIZE)];
    if shared.x64 {
        heap_ranges.push((HEAP64_EXTRA_BASE, HEAP64_EXTRA_SIZE));
    }
    let layout = Layout { images: &images, heap_blocks: &heap_blocks, heap_ranges: &heap_ranges, mapped: &mapped };
    let (all, private) = working_counts(&shared.vmem, &layout);
    (all * PAGE as u64, private * PAGE as u64)
}

/// The process's images: base and size.
fn loaded_images(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<(u32, u32)> {
    let mut images: Vec<(u32, u32)> = ctx.modules.borrow().iter().map(|m| (m.image_base, m.size)).collect();
    if ctx.image_base != 0 && !images.iter().any(|&(b, _)| b == ctx.image_base) {
        let pe = memory.read_u32(ctx.image_base + 0x3C).unwrap_or(0);
        let size = memory.read_u32(ctx.image_base + pe + 80).unwrap_or(0);
        if pe != 0 && size != 0 {
            images.push((ctx.image_base, size));
        }
    }
    images
}

const _: u32 = MEM_DECOMMIT;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::kernel::memory::HEAP_BASE;

    /// An address space that only keeps track: where reservations go, and
    /// which ranges were told their protection changed.
    #[derive(Default)]
    struct Space {
        next: u32,
        changed: Vec<(u64, u64)>,
    }
    impl GuestMemory for Space {
        fn read_bytes(&mut self, _va: u32, len: usize) -> Option<Vec<u8>> {
            Some(vec![0; len])
        }
        fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
            Some(())
        }
        fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
            Some(())
        }
        fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
            let at = self.next.max(preferred);
            self.next = at + size;
            Some(at)
        }
        fn map_exact(&mut self, _va: u32, _size: u32) -> bool {
            true
        }
        fn protection_changed(&mut self, va: u64, size: u64) {
            self.changed.push((va, size));
        }
    }

    /// What Firefox's updater asks for patching 161.0's xul.dll (#157):
    /// the old file whole, then bspatch's buffer for the patch's control,
    /// diff and extra blocks (uncompressed: the diff block is as large as
    /// the new file).
    const OLD_XUL: u32 = 180_561_024;
    const NEW_XUL: u32 = 182_761_100;
    /// Where the test's address space hands out regions (past the heaps).
    const POOL: u32 = 0x7000_0000;

    #[test]
    fn a_full_64_bit_heap_grows_for_patching_xul() {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let extra = (crate::kernel::memory::HEAP64_EXTRA_BASE, crate::kernel::memory::HEAP64_EXTRA_SIZE);
        ctx.shared.borrow_mut().heap.add_range(extra.0, extra.1);
        let mut space = Space { next: POOL, ..Space::default() };
        let old = heap_alloc(&ctx, &mut space, OLD_XUL).expect("the old file");
        // The fixed heap ranges cannot hold a second copy.
        assert_eq!(ctx.shared.borrow_mut().heap.clone().alloc(NEW_XUL), None);
        let new = heap_alloc(&ctx, &mut space, NEW_XUL).expect("the patch");
        let (old_end, new_end) = (old as u64 + OLD_XUL as u64, new as u64 + NEW_XUL as u64);
        assert!(old_end <= new as u64 || new_end <= old as u64, "{old:#x} and {new:#x} overlap");
        assert!(new_end <= crate::kernel::memory::NTDLL_HANDLE as u64);
        assert_eq!(ctx.shared.borrow().heap.size_of(new), Some(NEW_XUL));
        assert_eq!(ctx.shared.borrow().heap.extent_of(new), Some((NEW_XUL + 15) & !15));
        // The new memory is committed read-write memory, as VirtualQuery
        // tells it.
        let info = query(&ctx, &mut space, new + 0x1000);
        assert_eq!(info[4], MEM_COMMIT);
        assert_eq!(info[5], 0x04);
        // Freed and asked for again: the grown memory is the heap's.
        assert!(ctx.shared.borrow_mut().heap.free(new));
        let regions = ctx.shared.borrow().vmem.regions.len();
        assert_eq!(heap_alloc(&ctx, &mut space, NEW_XUL), Some(new));
        assert_eq!(ctx.shared.borrow().vmem.regions.len(), regions);
    }

    #[test]
    fn a_heap_grows_by_at_least_its_step() {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut space = Space { next: POOL, ..Space::default() };
        // Fill the fixed heap, then ask for a little more: one step, which
        // the next small blocks come from too.
        let fixed = crate::kernel::memory::HEAP_SIZE - 0x1000;
        assert!(heap_alloc(&ctx, &mut space, fixed).is_some());
        let first = heap_alloc(&ctx, &mut space, 0x100).unwrap();
        assert_eq!(space.next - first, HEAP_GROWTH);
        let second = heap_alloc(&ctx, &mut space, 0x100).unwrap();
        assert_eq!(second, first + 0x100);
        assert_eq!(space.next - first, HEAP_GROWTH);
    }

    /// GCC's cc1, a 32-bit program, takes more than the fixed 120 MiB with
    /// `malloc` to read `<windows.h>` (#2963); all of the C runtime's and
    /// COM's ways to the heap grow it.
    #[test]
    fn a_full_32_bit_heap_grows_for_malloc_too() {
        for (dll, name, args) in [
            ("msvcrt.dll", "malloc", vec![8_392_703]),
            ("msvcrt.dll", "calloc", vec![8_392_703, 1]),
            ("msvcrt.dll", "realloc", vec![0, 8_392_703]),
            ("msvcrt.dll", "??2@YAPAXI@Z", vec![8_392_703]),
            ("ole32.dll", "CoTaskMemAlloc", vec![8_392_703]),
            ("kernel32.dll", "HeapAlloc", vec![1, 0, 8_392_703]),
        ] {
            let ctx = ApiContext::default();
            let mut space = Space { next: POOL, ..Space::default() };
            let call = |space: &mut Space, dll: &str, name: &str, args: &[u32]| {
                let import = crate::kernel::pe::ImportName::ByName(name.into());
                let args = crate::kernel::syscall::Args::narrow(args);
                crate::kernel::syscall::SystemCalls::call(&ctx, space, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name}")).value
            };
            // (Something of it left, for what the calls themselves keep.)
            assert!(ctx.shared.borrow().heap.alloc(crate::kernel::memory::HEAP_SIZE - 0x10_0000).is_some());
            let block = call(&mut space, dll, name, &args);
            assert_eq!((block, space.next), (POOL, POOL + HEAP_GROWTH), "{name}");
            assert_eq!(ctx.shared.borrow().heap.size_of(block), Some(8_392_703), "{name}");
            // Moved to a larger block that does not fit there either.
            let moved = call(&mut space, "msvcrt.dll", "realloc", &[block, 20_000_000]);
            assert_eq!(moved, POOL + HEAP_GROWTH, "{name}");
            assert_eq!(ctx.shared.borrow().heap.size_of(block), None, "{name}");
        }
    }

    #[test]
    fn heap_alloc_and_realloc_take_bspatch_sizes() {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let extra = (crate::kernel::memory::HEAP64_EXTRA_BASE, crate::kernel::memory::HEAP64_EXTRA_SIZE);
        ctx.shared.borrow_mut().heap.add_range(extra.0, extra.1);
        let mut space = Space { next: POOL, ..Space::default() };
        let call = |space: &mut Space, name: &str, args: &[u32]| crate::win32::kernel32::dispatch(&ctx, space, name, args).unwrap().value;
        let old = call(&mut space, "HeapAlloc", &[1, 0, OLD_XUL]);
        assert_ne!(old, 0);
        let new = call(&mut space, "HeapAlloc", &[1, 0, NEW_XUL]);
        assert_ne!(new, 0);
        // Grown in place it cannot be (the block after it is in use): a
        // new block, the old one freed.
        let small = call(&mut space, "HeapAlloc", &[1, 0, 0x1000]);
        let grown = call(&mut space, "HeapReAlloc", &[1, 0, small, NEW_XUL]);
        assert_ne!(grown, 0);
        assert_eq!(ctx.shared.borrow().heap.size_of(small), None);
    }

    /// An address space that maps only where nothing is, as the CPU back
    /// ends do: a 32-bit process with its heap at HEAP_BASE.
    struct Mapped {
        ranges: BTreeMap<u32, u32>,
        /// Bytes written, and the most in one go.
        written: usize,
        largest_write: usize,
    }
    impl Mapped {
        fn new() -> Self {
            let mut ranges = BTreeMap::new();
            ranges.insert(HEAP_BASE, HEAP_BASE + crate::kernel::memory::HEAP_SIZE);
            Mapped { ranges, written: 0, largest_write: 0 }
        }
        fn free(&self, start: u32, size: u32) -> bool {
            let end = start as u64 + size as u64;
            start != 0 && end <= 0xC000_0000 && self.ranges.iter().all(|(&s, &e)| end <= s as u64 || start >= e)
        }
    }
    impl GuestMemory for Mapped {
        fn read_bytes(&mut self, _va: u32, len: usize) -> Option<Vec<u8>> {
            Some(vec![0; len])
        }
        fn write_bytes(&mut self, _va: u32, bytes: &[u8]) -> Option<()> {
            self.written += bytes.len();
            self.largest_write = self.largest_write.max(bytes.len());
            Some(())
        }
        fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
            Some(())
        }
        fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
            // Page-aligned, as the back ends' first choice may be.
            let mut at = preferred;
            while !self.free(at, size) {
                at = at.checked_add(PAGE)?;
            }
            self.ranges.insert(at, at + size);
            Some(at)
        }
        fn map_exact(&mut self, va: u32, size: u32) -> bool {
            if !self.free(va, size) {
                return false;
            }
            self.ranges.insert(va, va + size);
            true
        }
        fn unmap(&mut self, va: u32, _size: u32) -> bool {
            self.ranges.remove(&va).is_some()
        }
        fn mapped(&mut self) -> Vec<(u64, u64)> {
            self.ranges.iter().map(|(&s, &e)| (s as u64, e as u64 - 1)).collect()
        }
    }

    const MIB: u32 = 0x10_0000;

    fn kernel32(ctx: &ApiContext, memory: &mut Mapped, name: &str, args: &[u32]) -> u32 {
        crate::win32::xp::dispatch(ctx, memory, name, args).unwrap().value
    }

    #[test]
    fn a_32_bit_reservation_is_on_the_allocation_granularity() {
        let ctx = ApiContext::default();
        let mut space = Mapped::new();
        // A page taken just past the pool's start: the next reservation is
        // not page-aligned where the back end first finds room.
        assert!(space.map_exact(crate::kernel::memory::POOL_BASE, PAGE));
        let at = kernel32(&ctx, &mut space, "VirtualAlloc", &[0, MIB, MEM_RESERVE | MEM_COMMIT, 0x04]);
        assert_ne!(at, 0);
        assert_eq!(at % GRANULARITY, 0, "{at:#x}");
        // Not from the heap: the heap is no reservation to commit in.
        assert!(!(HEAP_BASE..HEAP_BASE + crate::kernel::memory::HEAP_SIZE).contains(&at));
    }

    #[test]
    fn a_32_bit_jemalloc_chunk_is_where_it_asks_for_it() {
        // mozjemalloc's pages_map_aligned (#172): reserve size + alignment
        // - page, release it, then ask for the aligned address inside the
        // range it just had.
        let ctx = ApiContext::default();
        let mut space = Mapped::new();
        let first = kernel32(&ctx, &mut space, "VirtualAlloc", &[0, 2 * MIB - PAGE, MEM_RESERVE | MEM_COMMIT, 0x04]);
        assert_ne!(first, 0);
        assert_eq!(kernel32(&ctx, &mut space, "VirtualFree", &[first, 0, MEM_RELEASE]), 1);
        let aligned = (first + MIB - 1) & !(MIB - 1);
        let chunk = kernel32(&ctx, &mut space, "VirtualAlloc", &[aligned, MIB, MEM_RESERVE | MEM_COMMIT, 0x04]);
        assert_eq!(chunk, aligned);
        // Asked for again while it is taken: ERROR_INVALID_ADDRESS, not
        // some other address.
        assert_eq!(kernel32(&ctx, &mut space, "VirtualAlloc", &[aligned, MIB, MEM_RESERVE | MEM_COMMIT, 0x04]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 487);
        // Inside the heap: taken too.
        assert_eq!(kernel32(&ctx, &mut space, "VirtualAlloc", &[0x90_0000, MIB, MEM_RESERVE | MEM_COMMIT, 0x04]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 487);
    }

    #[test]
    fn a_32_bit_reservation_is_committed_page_by_page_and_queried() {
        let ctx = ApiContext::default();
        let mut space = Mapped::new();
        let base = kernel32(&ctx, &mut space, "VirtualAlloc", &[0, 4 * GRANULARITY, MEM_RESERVE, 0x04]);
        assert_ne!(base, 0);
        assert_eq!(kernel32(&ctx, &mut space, "VirtualAlloc", &[base + 0x1234, 0x10, MEM_COMMIT, 0x04]), base + 0x1000);
        let reserved = query(&ctx, &mut space, base);
        assert_eq!((reserved[0], reserved[1], reserved[3], reserved[4]), (base, base, PAGE, MEM_RESERVE));
        let committed = query(&ctx, &mut space, base + 0x1000);
        assert_eq!((committed[1], committed[3], committed[4], committed[5]), (base, PAGE, MEM_COMMIT, 0x04));
        // Decommitted, then released: free again.
        assert_eq!(kernel32(&ctx, &mut space, "VirtualFree", &[base + 0x1000, PAGE, MEM_DECOMMIT]), 1);
        assert_eq!(query(&ctx, &mut space, base + 0x1000)[4], MEM_RESERVE);
        assert_eq!(kernel32(&ctx, &mut space, "VirtualFree", &[base, 0, MEM_RELEASE]), 1);
        assert_eq!(query(&ctx, &mut space, base)[4], MEM_FREE);
        // Released again: nothing there.
        assert_eq!(kernel32(&ctx, &mut space, "VirtualFree", &[base, 0, MEM_RELEASE]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 487);
    }

    #[test]
    fn a_large_reservation_decommitted_whole_zeroes_only_its_committed_pages() {
        // A JIT's or GC's heap: 1 GiB reserved, two pages used, then
        // VirtualFree(base, 0, MEM_DECOMMIT). Only those pages are zeroed,
        // in no piece larger than a fill's (#348), not a 1 GiB buffer.
        let ctx = ApiContext::default();
        let mut space = Mapped::new();
        let base = kernel32(&ctx, &mut space, "VirtualAlloc", &[0, 0x4000_0000, MEM_RESERVE, 0x04]);
        assert_ne!(base, 0);
        assert_eq!(kernel32(&ctx, &mut space, "VirtualAlloc", &[base + 0x10_0000, 2 * PAGE, MEM_COMMIT, 0x04]), base + 0x10_0000);
        space.written = 0;
        space.largest_write = 0;
        assert_eq!(kernel32(&ctx, &mut space, "VirtualFree", &[base, 0, MEM_DECOMMIT]), 1);
        assert_eq!(space.written, 2 * PAGE as usize);
        assert!(space.largest_write <= crate::kernel::memory::FILL_PIECE);
        assert_eq!(query(&ctx, &mut space, base + 0x10_0000)[4], MEM_RESERVE);
    }

    #[test]
    fn a_32_bit_process_keeps_large_reservations_below_2_gib() {
        let ctx = ApiContext::default();
        let mut space = Mapped::new();
        let at = alloc(&ctx, &mut space, 0, 0x2000_0000, MEM_RESERVE, 0x04).unwrap();
        assert!(at as u64 + 0x2000_0000 <= 0x8000_0000, "{at:#x}");
        // A 64-bit one puts them high.
        ctx.shared.borrow_mut().x64 = true;
        assert_eq!(alloc(&ctx, &mut space, 0, 0x2000_0000, MEM_RESERVE, 0x04), Ok(0x8000_0000));
        // A size that wraps the address space is refused, not a panic.
        ctx.shared.borrow_mut().x64 = false;
        assert_eq!(alloc(&ctx, &mut space, 0, u32::MAX, MEM_RESERVE, 0x04), Err(8));
        assert!(alloc(&ctx, &mut space, 0x7000_0000, u32::MAX - 0x100, MEM_RESERVE, 0x04).is_err());
    }

    #[test]
    fn ranges_split_where_protection_changes() {
        let mut ranges = BTreeMap::new();
        set_range(&mut ranges, 0x1000, 0x5000, Some(0x04));
        set_range(&mut ranges, 0x2000, 0x3000, Some(0x40));
        assert_eq!(range_at(&ranges, 0x1000), Some(0x04));
        assert_eq!(range_at(&ranges, 0x2FFF), Some(0x40));
        assert_eq!(range_at(&ranges, 0x3000), Some(0x04));
        assert_eq!(range_at(&ranges, 0x5000), None);
        set_range(&mut ranges, 0x0000, 0x2800, None);
        assert_eq!(range_at(&ranges, 0x1000), None);
        assert_eq!(range_at(&ranges, 0x2800), Some(0x40));
        assert_eq!(ranges.len(), 2);
    }

    #[test]
    fn code_runs_only_where_the_program_said_so() {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut space = Space::default();
        // VirtualAlloc(RW), then VirtualProtect(RX): the CPU back end is
        // told, and asks again.
        let data = alloc(&ctx, &mut space, 0, 0x3000, MEM_RESERVE | MEM_COMMIT, 0x04).unwrap();
        assert_eq!(executable(&ctx, &mut space, data as u64 + 0x1000), Some(false));
        assert_eq!(protect(&ctx, &mut space, data + 0x1000, 0x1000, 0x20), Some(0x04));
        assert_eq!(space.changed.last(), Some(&(data as u64 + 0x1000, 0x1000)));
        assert_eq!(executable(&ctx, &mut space, data as u64 + 0x1234), Some(true));
        assert_eq!(executable(&ctx, &mut space, data as u64 + 0x2000), Some(false));
        // Reserved, not committed: the reservation's protection.
        let reserved = alloc(&ctx, &mut space, 0, 0x2000, MEM_RESERVE, 0x01).unwrap();
        assert_eq!(executable(&ctx, &mut space, reserved as u64), Some(false));
        alloc(&ctx, &mut space, reserved, 0x1000, MEM_COMMIT, 0x40).unwrap();
        assert_eq!(executable(&ctx, &mut space, reserved as u64), Some(true));
        assert_eq!(space.changed.last(), Some(&(reserved as u64, 0x1000)));
        // Committed again: the new protection (a JIT's code page).
        let jit = alloc(&ctx, &mut space, 0, 0x1000, MEM_RESERVE | MEM_COMMIT, 0x04).unwrap();
        alloc(&ctx, &mut space, jit, 0x1000, MEM_COMMIT, 0x20).unwrap();
        assert_eq!(executable(&ctx, &mut space, jit as u64), Some(true));
        alloc(&ctx, &mut space, jit, 0x1000, MEM_COMMIT, 0x04).unwrap();
        assert_eq!(executable(&ctx, &mut space, jit as u64), Some(false));
        // Above 4 GiB, or memory OTW does not describe: the back end's call.
        assert_eq!(executable(&ctx, &mut space, 0x1_0000_0000), None);
        assert_eq!(executable(&ctx, &mut space, 0x7000_0000), None);
    }

    #[test]
    fn a_programs_own_memory_is_told_from_otws_code() {
        // Where a 32-bit dispatch with DEP on takes no frame handler
        // (`seh32::takes_handler`, #1593): VirtualAlloc'd memory, executable
        // or not, and the heap; not OTW's thunks.
        let ctx = ApiContext::default();
        let mut space = Space::default();
        let rwx = alloc(&ctx, &mut space, 0, 0x1000, MEM_RESERVE | MEM_COMMIT, 0x40).unwrap();
        let rw = alloc(&ctx, &mut space, 0, 0x1000, MEM_RESERVE | MEM_COMMIT, 0x04).unwrap();
        assert!(program_data(&ctx, &mut space, rwx + 7));
        assert!(program_data(&ctx, &mut space, rw));
        assert!(program_data(&ctx, &mut space, HEAP_BASE + 0x2_0000));
        assert!(!program_data(&ctx, &mut space, crate::kernel::iat::THUNK_BASE + 0x40));
    }

    #[test]
    fn heap_memory_runs_only_in_executable_heaps_or_when_protected_so() {
        let ctx = ApiContext::default();
        let mut space = Space::default();
        let block = HEAP_BASE + 0x10_0000;
        assert_eq!(executable(&ctx, &mut space, block as u64), Some(false));
        // VirtualProtect on heap memory (a hand-made thunk).
        assert_eq!(protect(&ctx, &mut space, block + 0x10, 0x20, 0x40), Some(0x04));
        assert_eq!(executable(&ctx, &mut space, block as u64), Some(true));
        assert_eq!(executable(&ctx, &mut space, block as u64 + 0x1000), Some(false));
        // HeapCreate(HEAP_CREATE_ENABLE_EXECUTE).
        ctx.shared.borrow_mut().vmem.executable_heap = true;
        assert_eq!(executable(&ctx, &mut space, block as u64 + 0x1000), Some(true));
    }

    #[test]
    fn the_working_set_is_counted_as_it_is_listed() {
        // GetProcessMemoryInfo counts by ranges what QueryWorkingSet lists
        // page by page: the same numbers, overlaps and all.
        let mut state = State::default();
        // A reservation with committed runs (0 is reserved only).
        let pages = vec![0x04, 0x04, 0, 0x02, 0, 0, 0x40, 0x04];
        state.regions.insert(0x10_0000, Region { size: pages.len() as u32 * PAGE, protect: 0x04, pages });
        // A high one with two committed pieces (one not a whole page) and
        // a low mirror.
        let mut chunks = BTreeMap::new();
        chunks.insert(0x1_0000_0000u64, 0x3000u64);
        chunks.insert(0x1_0001_0000u64, 0x1800u64);
        state.high.insert(0x1_0000_0000, HighRegion { size: 0x10_0000, alias: Some(0x0800_0000), chunks, ..HighRegion::reserved(0x10_0000, 4) });
        // An image overlapping the reservation's last pages, heap blocks
        // (two in one page, one across pages) and mapped memory over all
        // of it.
        let images = [(0x10_6000u32, 0x5800u32)];
        let heap_blocks = [(0x40_0010u32, 0x20u32), (0x40_0100, 0x10), (0x40_2ff0, 0x20)];
        let heap_ranges = [(0x40_0000u32, 0x10_0000u32)];
        let mapped = [(0xF_0000u64, 0x12_0FFFu64), (0x40_0000, 0x40_FFFF), (0x0800_0000, 0x0800_2FFF), (0x2000_0800, 0x2000_17FF)];
        let layout = Layout { images: &images, heap_blocks: &heap_blocks, heap_ranges: &heap_ranges, mapped: &mapped };
        let listed = working_pages(&state, &layout);
        let private = listed.values().filter(|p| !p.shared).count() as u64;
        assert_eq!(working_counts(&state, &layout), (listed.len() as u64, private));
        assert!(private < listed.len() as u64, "some pages are an image's");
    }

    /// The .NET Framework's runtime, started by a native host
    /// (ICLRRuntimeHost::Start), commits the reserved part of the
    /// thread's stack (#444): its pages are there, the commit succeeds.
    #[test]
    fn committing_a_threads_stack_succeeds() {
        struct Teb(Vec<u8>);
        impl GuestMemory for Teb {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.0.get(va as usize..va as usize + len).map(<[u8]>::to_vec)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.0.get_mut(va as usize..va as usize + bytes.len())?.copy_from_slice(bytes);
                Some(())
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.write_bytes(va, &value.to_le_bytes())
            }
            fn current_tib(&self) -> u32 {
                0x100
            }
        }
        let ctx = ApiContext::default();
        let mut memory = Teb(vec![0; 0x1000]);
        let (limit, base) = (0x10_0000, 0x20_0000);
        let _ = memory.write_u32(0x100 + 4, base);
        let _ = memory.write_u32(0x100 + 8, limit);
        // What clr.dll asked for: the stack above its guard page.
        assert_eq!(alloc(&ctx, &mut memory, limit + PAGE, 0xF000, MEM_COMMIT, 0x04), Ok(limit + PAGE));
        assert_eq!(alloc(&ctx, &mut memory, base - 0x10, 0x10, MEM_COMMIT, 0x04), Ok(base - PAGE));
        // Past its top, or reserving there: not the stack's to give.
        assert_eq!(alloc(&ctx, &mut memory, base - PAGE, 2 * PAGE, MEM_COMMIT, 0x04).ok(), None);
        assert!(alloc(&ctx, &mut memory, limit + PAGE, PAGE, MEM_COMMIT | MEM_RESERVE, 0x04) != Ok(limit + PAGE));
    }

    #[test]
    fn a_stack_shows_a_guard_page_between_its_reserved_and_committed_parts() {
        // The .NET runtime looks for the guard page before it prints an
        // unhandled exception (without one it takes the stack as spent and
        // says "Stack overflow.").
        let (limit, base) = (0x10_0000, 0x20_0000);
        let reserved = stack_region(limit, base, limit + 0x3000);
        assert_eq!(reserved, [limit + 0x3000, limit, 4, STACK_RESERVED - 0x3000, MEM_RESERVE, 0, MEM_PRIVATE]);
        let guard = stack_region(limit, base, limit + STACK_RESERVED);
        assert_eq!((guard[3], guard[4], guard[5] & PAGE_GUARD), (PAGE, MEM_COMMIT, PAGE_GUARD));
        let committed = stack_region(limit, base, base - PAGE);
        assert_eq!((committed[1], committed[3], committed[4], committed[5]), (limit, PAGE, MEM_COMMIT, 4));
        // Every part has the stack's bottom as its allocation base (the
        // runtime's stack limit).
        assert!([reserved, guard, committed].iter().all(|r| r[1] == limit));
        // A stack too small for the parts is committed whole.
        assert_eq!(stack_region(limit, limit + 0x8000, limit)[4], MEM_COMMIT);
    }

    #[test]
    fn a_stack_whose_base_is_not_page_aligned_ends_its_regions_on_a_page() {
        // #231: the 64-bit first thread's StackBase is its first RSP,
        // 0x1fff00. Its top page's region ended at 0x1fff00, inside that
        // page: a walk from base + size to base + size asked for 0x1fff00
        // again and again (Firefox's search for room near a module).
        let (limit, base) = (0x1_0000, 0x1f_ff00);
        let top = stack_region(limit, base, 0x1f_f000);
        assert_eq!((top[0], top[3]), (0x1f_f000, PAGE));
        assert_eq!(top[0] + top[3], 0x20_0000, "the region ends on a page boundary");
        // Walking the stack's regions from its bottom ends past its base.
        let mut at = limit;
        let mut steps = 0;
        while at < base {
            let region = stack_region(limit, base, at & !(PAGE - 1));
            assert!(region[0] + region[3] > at, "no progress at {at:#x}: {region:x?}");
            assert_eq!((region[0] + region[3]) % PAGE, 0);
            at = region[0] + region[3];
            steps += 1;
            assert!(steps < 8);
        }
    }

    #[test]
    fn a_walk_of_the_regions_always_goes_on() {
        // What Firefox does to find a free region (MMPolicy's FindRegion):
        // from any address, the next is BaseAddress + RegionSize. With the
        // 64-bit first thread's stack (StackBase its first RSP, 0x1fff00)
        // as the only thing described, every walk must leave each page.
        struct Tib64;
        const TEB: u32 = 0x7000;
        impl GuestMemory for Tib64 {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                let value: u32 = match va {
                    v if v == TEB + 8 => 0x1f_ff00,
                    v if v == TEB + 16 => 0x1_0000,
                    _ => 0,
                };
                Some(value.to_le_bytes().iter().copied().cycle().take(len).collect())
            }
            fn write_bytes(&mut self, _: u32, _: &[u8]) -> Option<()> {
                Some(())
            }
            fn write_u32(&mut self, _: u32, _: u32) -> Option<()> {
                Some(())
            }
            fn ptr_size(&self) -> u32 {
                8
            }
            fn current_tib(&self) -> u32 {
                TEB
            }
            fn mapped(&mut self) -> Vec<(u64, u64)> {
                // The stack's mapping, up to its page-aligned end.
                vec![(0x1_0000, 0x1F_FFFF)]
            }
        }
        let ctx = ApiContext::default();
        let mut memory = Tib64;
        for start in [0x1_0000, 0x1f_ef00, 0x1f_f000, 0x1f_ff00, 0x1f_ffff] {
            let mut at = start;
            for _ in 0..16 {
                if at >= 0x20_0000 {
                    break;
                }
                let region = query(&ctx, &mut memory, at);
                assert!(region[0] + region[3] > at, "stuck at {at:#x}: {region:x?}");
                at = region[0] + region[3];
            }
            assert!(at >= 0x20_0000, "a walk from {start:#x} left the stack");
        }
    }

    #[test]
    fn a_32_bit_threads_stack_has_its_bottom_as_allocation_base() {
        // 32-bit xul.dll sizes the main thread's stack as TEB StackBase
        // minus VirtualQuery(esp).AllocationBase and asserts it is over
        // 1 MiB (#172). A 32-bit TIB has StackBase at 4, StackLimit at 8.
        struct Tib32;
        const TIB: u32 = 0x7000;
        impl GuestMemory for Tib32 {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                let value: u32 = match va {
                    v if v == TIB + 4 => 0x20_0000,
                    v if v == TIB + 8 => 0x10_0000,
                    _ => 0,
                };
                Some(value.to_le_bytes().iter().copied().cycle().take(len).collect())
            }
            fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
                Some(())
            }
            fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
                Some(())
            }
            fn current_tib(&self) -> u32 {
                TIB
            }
            fn mapped(&mut self) -> Vec<(u64, u64)> {
                // The stack's mapping, merged with what is below it.
                vec![(0x1_0000, 0x1F_FFFF)]
            }
        }
        let ctx = ApiContext::default();
        let info = query(&ctx, &mut Tib32, 0x1F_F90C);
        assert_eq!(info[1], 0x10_0000);
        assert_eq!(0x20_0000 - info[1], 0x10_0000);
        assert_eq!((info[4], info[6]), (MEM_COMMIT, MEM_PRIVATE));
    }

    #[test]
    fn heap_pages_query_as_read_write_until_an_executable_heap_is_made() {
        let ctx = ApiContext::default();
        let mut space = Mapped::new();
        let extra = crate::kernel::memory::HEAP64_EXTRA_BASE;
        let extra_size = crate::kernel::memory::HEAP64_EXTRA_SIZE;
        assert!(space.map_exact(extra, extra_size));
        for addr in [crate::kernel::iat::THUNK_BASE, crate::kernel::layout::SENTINEL_BASE, crate::kernel::memory::SHARED_USER_DATA, crate::kernel::layout::TIB_BASE] {
            assert!(space.map_exact(addr, PAGE));
        }

        // Default 32-bit process heap: PAGE_READWRITE (0x04).
        let page = HEAP_BASE + 0x2000;
        let info = query(&ctx, &mut space, page + 0x40);
        assert_eq!(info, [page, HEAP_BASE, 0x04, crate::kernel::memory::HEAP_SIZE - 0x2000, MEM_COMMIT, 0x04, MEM_PRIVATE]);
        // In a 32-bit process HEAP64_EXTRA_BASE is not heap memory; OTW's
        // own thunks and data keep PAGE_EXECUTE_READWRITE (0x40).
        for addr in [extra + 0x1000, crate::kernel::iat::THUNK_BASE, crate::kernel::layout::SENTINEL_BASE, crate::kernel::memory::SHARED_USER_DATA, crate::kernel::layout::TIB_BASE] {
            let q = query(&ctx, &mut space, addr);
            assert_eq!((q[2], q[4], q[5], q[6]), (0x40, MEM_COMMIT, 0x40, MEM_PRIVATE), "{addr:#x}");
        }

        // In a 64-bit process HEAP64_EXTRA_BASE is heap memory too.
        ctx.shared.borrow_mut().x64 = true;
        let q64 = query(&ctx, &mut space, extra + 0x1000);
        assert_eq!(q64, [extra + 0x1000, extra, 0x04, extra_size - 0x1000, MEM_COMMIT, 0x04, MEM_PRIVATE]);

        // VirtualProtect splits and coalesces regions inside the heap.
        assert_eq!(protect(&ctx, &mut space, page, 2 * PAGE, 0x02), Some(0x04));
        assert_eq!(query(&ctx, &mut space, HEAP_BASE + PAGE)[3], PAGE, "ends before the read-only pages");
        assert_eq!(query(&ctx, &mut space, page), [page, HEAP_BASE, 0x04, 2 * PAGE, MEM_COMMIT, 0x02, MEM_PRIVATE]);
        assert_eq!(query(&ctx, &mut space, page + 2 * PAGE)[5], 0x04);
        assert_eq!(protect(&ctx, &mut space, page, 2 * PAGE, 0x04), Some(0x02));
        assert_eq!(query(&ctx, &mut space, HEAP_BASE + PAGE)[3], crate::kernel::memory::HEAP_SIZE - PAGE, "coalesced again");

        // HeapCreate without HEAP_CREATE_ENABLE_EXECUTE leaves the heap PAGE_READWRITE.
        assert_ne!(kernel32(&ctx, &mut space, "HeapCreate", &[0, 0, 0]), 0);
        assert_eq!(query(&ctx, &mut space, page + 4 * PAGE)[5], 0x04);

        // HeapCreate(HEAP_CREATE_ENABLE_EXECUTE): untouched heap pages report 0x40.
        assert_ne!(kernel32(&ctx, &mut space, "HeapCreate", &[0x4_0000, 0, 0]), 0);
        let exec = query(&ctx, &mut space, page + 4 * PAGE);
        assert_eq!((exec[2], exec[5]), (0x40, 0x40));
        assert_eq!(query(&ctx, &mut space, extra + 0x1000)[5], 0x40);
    }

    #[test]
    fn rtl_create_heap_with_enable_execute_marks_heap_executable() {
        let ctx = ApiContext::default();
        let mut space = Mapped::new();
        let page = HEAP_BASE + 0x4000;
        assert_eq!(query(&ctx, &mut space, page)[5], 0x04);
        let outcome = crate::win32::ntnative::call(&ctx, &mut space, "RtlCreateHeap", &[0, 0, 0, 0, 0, 0]).unwrap();
        assert_ne!(outcome.wide, Some(0));
        assert_eq!(query(&ctx, &mut space, page)[5], 0x04);
        let outcome = crate::win32::ntnative::call(&ctx, &mut space, "RtlCreateHeap", &[0x4_0000, 0, 0, 0, 0, 0]).unwrap();
        assert_ne!(outcome.wide, Some(0));
        assert_eq!(query(&ctx, &mut space, page)[5], 0x40);
    }

    #[test]
    fn heap_regions_split_around_an_image_mapped_inside_the_heap_range() {
        let ctx = ApiContext::default();
        let mut space = Mapped::new();
        let image_base = HEAP_BASE + 0x10_0000;
        let image_size = 0x1_0000;
        ctx.modules.borrow_mut().push(crate::win32::LoadedModule {
            name: "INHEAP.dll".into(),
            image_base,
            size: image_size,
            ..Default::default()
        });
        // Before the image: stops at image_base.
        let before = query(&ctx, &mut space, HEAP_BASE + PAGE);
        assert_eq!((before[1], before[3], before[5]), (HEAP_BASE, image_base - (HEAP_BASE + PAGE), 0x04));
        // Inside the image: MEM_IMAGE with its own AllocationBase.
        let inside = query(&ctx, &mut space, image_base + PAGE);
        assert_eq!((inside[1], inside[6]), (image_base, MEM_IMAGE));
        // After the image: AllocationBase starts after the image, not at image_base.
        let after = query(&ctx, &mut space, image_base + image_size);
        assert_eq!((after[1], after[5], after[6]), (image_base + image_size, 0x04, MEM_PRIVATE));
    }
}
