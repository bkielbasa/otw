//! A program's committed memory, made when first touched and given back when decommitted (#2284): the frames, the page tables and the counts around `otw_vm::kernel::demand_zero`.
//!
//! A commit above 4 GiB (`GuestMemory::map_shared`) holds no frame; the
//! page fault and the kernel's own reads and writes of the program's
//! memory both come through `Runner::fault_in`, which takes a zeroed
//! frame for the page then and maps it at the address touched (the
//! chunk's own, or its window below 4 GiB). A decommit, a discard (a
//! reset too) and a release (`decommit_at`, `discard_at`, `unmap_shared`)
//! unmap the frames on every CPU and hand them back to the heap. Below
//! 4 GiB a program's memory was made when touched already; a decommit
//! there now frees its pages too instead of writing zeros over them.
//!
//! The commit charge (#2341) is Windows': a commit charges its pages, a
//! discard keeps the charge, a decommit takes it off and a commit of the
//! decommitted pages charges them again; below 4 GiB VirtualAlloc's
//! commits are charged as ranges (`commit_at`) and taken off at a
//! decommit or when their region is unmapped.
//!
//! All of it is done with the process's lock, as every change of its
//! page tables is.

use core::sync::atomic::{AtomicU64, Ordering};

use otw_vm::kernel::demand_zero::{self, DemandZero, Touch, Usage};

use super::*;

/// Of every process's committed memory made when touched (4 KiB each):
/// the commit charge, the frames held, the frames taken (each zeroed
/// once, then) and the frames given back.
static CHARGED: AtomicU64 = AtomicU64::new(0);
static HELD: AtomicU64 = AtomicU64::new(0);
/// Of the charge, the pages below 4 GiB (no frame is counted for them).
static PLAIN: AtomicU64 = AtomicU64::new(0);
static TAKEN: AtomicU64 = AtomicU64::new(0);
static GIVEN_BACK: AtomicU64 = AtomicU64::new(0);
/// A program's own pages below 4 GiB freed by a decommit or a discard.
static FREED_LOW: AtomicU64 = AtomicU64::new(0);

/// A line in the log each time this many more frames were taken or given
/// back (64 MiB).
const REPORT_EVERY: u64 = 0x4000;

/// The commit limit, the commit charge of all processes and how much of
/// the charge has no memory behind it yet, in bytes
/// (`platform::load::commit`: GlobalMemoryStatusEx's page file numbers).
/// With no paging file the limit is the machine's memory. The charge is
/// what programs committed with VirtualAlloc (a discard or a reset keeps
/// it, a decommit takes it off, #2341); heaps, stacks and images are not
/// in it. The part with no memory yet is counted above 4 GiB only, where
/// the frames are this table's (committed and not touched, or discarded).
pub(crate) fn commit_charge() -> (u64, u64, u64) {
    let charged = CHARGED.load(Ordering::Relaxed);
    let untouched = charged.saturating_sub(PLAIN.load(Ordering::Relaxed)).saturating_sub(HELD.load(Ordering::Relaxed));
    (crate::memory().0 as u64, charged * PAGE, untouched * PAGE)
}

/// The pages charged above 4 GiB: what a commit there is refused
/// against, as it was before the commits below 4 GiB were counted (those
/// are counted and shown, and refuse nothing yet).
fn charged_above() -> u64 {
    CHARGED.load(Ordering::Relaxed).saturating_sub(PLAIN.load(Ordering::Relaxed))
}

/// The counts: (charged, held, taken, given back, freed below 4 GiB), in
/// pages of 4 KiB.
fn committed_counts() -> (u64, u64, u64, u64, u64) {
    let get = |count: &AtomicU64| count.load(Ordering::Relaxed);
    (get(&CHARGED), get(&HELD), get(&TAKEN), get(&GIVEN_BACK), get(&FREED_LOW))
}

fn report_if_moved(before: u64) {
    let now = TAKEN.load(Ordering::Relaxed) + GIVEN_BACK.load(Ordering::Relaxed) + FREED_LOW.load(Ordering::Relaxed);
    if before / REPORT_EVERY == now / REPORT_EVERY {
        return;
    }
    let (charged, held, taken, given_back, freed_low) = committed_counts();
    log!(
        "OTW kernel: [mem] committed memory: {} MiB charged (commits less decommits, a discard keeps its charge; {} MiB of it below 4 GiB), {} MiB held of what is made when touched above 4 GiB; so far {} MiB taken, {} MiB given back, {} MiB of decommitted pages below 4 GiB freed (heap: {} MiB free); {} unmaps waited for a reader of the frames (#2339)",
        charged >> 8,
        PLAIN.load(Ordering::Relaxed) >> 8,
        held >> 8,
        taken >> 8,
        given_back >> 8,
        freed_low >> 8,
        crate::memory().1 >> 20,
        // (How often a frame would have been freed under a copy made
        // without the process's lock, or a run of the x86 interpreter.)
        otw_vm::kernel::frame_readers::waited()
    );
}

/// A table's counts: its usage, and how many of the pages charged are
/// outside its chunks.
fn counts(table: &DemandZero) -> (Usage, u64) {
    (table.usage(), table.plain())
}

fn moved((before, plain_before): (Usage, u64), (after, plain_after): (Usage, u64)) {
    PLAIN.fetch_add(plain_after.wrapping_sub(plain_before), Ordering::Relaxed);
    let activity = TAKEN.load(Ordering::Relaxed) + GIVEN_BACK.load(Ordering::Relaxed) + FREED_LOW.load(Ordering::Relaxed);
    // (Two's complement: a count that fell is added as its difference.)
    CHARGED.fetch_add(after.charged.wrapping_sub(before.charged), Ordering::Relaxed);
    HELD.fetch_add(after.present.wrapping_sub(before.present), Ordering::Relaxed);
    TAKEN.fetch_add(after.zeroed - before.zeroed, Ordering::Relaxed);
    GIVEN_BACK.fetch_add(after.given_back - before.given_back, Ordering::Relaxed);
    report_if_moved(activity);
}

const FRAME: core::alloc::Layout = match core::alloc::Layout::from_size_align(4096, 4096) {
    Ok(layout) => layout,
    Err(_) => panic!("a frame's layout"),
};

/// A frame of zeros (its physical address): the one time it is zeroed.
fn zeroed_frame() -> Option<u64> {
    // SAFETY: a fresh allocation of a frame's size.
    let frame = unsafe { alloc::alloc::alloc_zeroed(FRAME) };
    (!frame.is_null()).then(|| crate::paging::to_physical(frame as u64))
}

fn free_frame(frame: u64) {
    // SAFETY: taken by `zeroed_frame`, and no page table names it any more.
    unsafe { alloc::alloc::dealloc(crate::paging::to_virtual(frame) as *mut u8, FRAME) };
}

/// A process's table of committed memory, counted into the system's.
pub(super) struct Committed {
    pid: u32,
    table: RefCell<DemandZero>,
}

impl Committed {
    pub(super) fn new(pid: u32) -> Self {
        Self { pid, table: RefCell::new(DemandZero::new(free_frame)) }
    }

    fn with<R>(&self, change: impl FnOnce(&mut DemandZero) -> R) -> R {
        let mut table = self.table.borrow_mut();
        let before = counts(&table);
        let result = change(&mut table);
        moved(before, counts(&table));
        result
    }
}

impl Drop for Committed {
    fn drop(&mut self) {
        // (The process's page tables are gone or go with it, and none of
        // its threads runs. A table a given-up thread was stopped in the
        // middle of stays as it is, with its frames.)
        let Ok(mut table) = self.table.try_borrow_mut() else { return };
        let before = counts(&table);
        table.clear();
        let usage = table.usage();
        moved(before, counts(&table));
        if usage.zeroed != 0 {
            log!(
                "OTW kernel: process {:#x}'s committed memory made when touched: {} KiB taken in all, {} KiB given back",
                self.pid,
                usage.zeroed * 4,
                usage.given_back * 4
            );
        }
    }
}

impl Runner {
    /// Commit [va, va + size) (whole pages), seen at `alias` too: no page
    /// is made until it is touched. False when the machine's memory is
    /// committed already (Windows' commit limit, with no paging file).
    pub(super) fn commit(&self, va: u64, size: u64, alias: Option<u64>) -> bool {
        let limit = crate::memory().0 as u64 / PAGE;
        if charged_above() + size / PAGE > limit {
            log!("[mem] no memory to commit {size:#x} bytes at {va:#x}: {} MiB of {} committed", charged_above() >> 8, limit >> 8);
            return false;
        }
        if !self.committed.with(|table| table.commit(va, size, alias)) {
            return false;
        }
        // What was there goes (pages of the window below 4 GiB touched
        // before this commit).
        match alias {
            Some(low) => self.space.unmap_runs(&[(va, size), (low, size)]),
            None => self.space.unmap(va, size),
        }
        self.reserve(va, size);
        if let Some(low) = alias {
            self.reserve(low, size);
        }
        true
    }

    /// The chunk committed at `va` goes, with its frames: its size and
    /// alias, for the caller to unmap (`unmap_range`) before
    /// `give_back`.
    pub(super) fn release_committed(&self, va: u64) -> Option<demand_zero::Released> {
        self.committed.with(|table| table.release(va))
    }

    /// Frames no page table names any more go back to the heap.
    pub(super) fn give_back(&self, frames: Vec<u64>) {
        self.committed.with(|table| table.give_back(frames));
    }

    /// The program's rights to committed pages not made yet.
    pub(super) fn note_committed_access(&self, va: u64, size: u64, access: memory::PageAccess) {
        if let Ok(mut table) = self.committed.table.try_borrow_mut() {
            table.set_access(va, size, access);
        }
    }

    /// The page at `address` of committed memory made when touched: its
    /// frame mapped there, taken zeroed the first time. None: the address
    /// is in no such memory; false: no memory is left for the page.
    pub(super) fn fault_in_committed(&self, address: u64) -> Option<bool> {
        let page = address & !(PAGE - 1);
        match self.committed.with(|table| table.touch(page, zeroed_frame)) {
            Touch::Elsewhere => None,
            Touch::NoMemory => {
                log!("[mem] no memory for the committed page at {address:#x}");
                Some(false)
            }
            Touch::Page { frame, access, .. } => {
                if !self.space.map_frames(page, frame, PAGE) {
                    return Some(false);
                }
                // The rights it was given before it was there (a guard
                // page), as for pages filled from a file.
                if access != memory::PageAccess::ReadWrite {
                    self.space.set_access(page, PAGE, access);
                }
                Some(true)
            }
        }
    }

    /// [va, va + len) reads as zeros and its whole pages are given back
    /// (`GuestMemory::discard_at`: DiscardVirtualMemory, MEM_RESET),
    /// still charged as committed (#2341). False where this cannot be
    /// done (nothing is changed then, and the caller writes zeros).
    pub(super) fn discard(&self, va: u64, len: u64) -> bool {
        let Some(dropped) = self.committed.with(|table| table.discard(va, len)) else {
            return self.discard_own(va, len);
        };
        self.drop_frames(dropped);
        true
    }

    /// Whether the program's page at `page` has a frame
    /// (`GuestMemory::page_made`): committed memory's in its table, seen
    /// at either of its addresses, any other page's in the page tables.
    pub(super) fn page_made(&self, page: u64) -> bool {
        self.committed.table.borrow().frame(page).is_some() || self.space.is_mapped(page)
    }

    /// `discard`, of pages decommitted (`GuestMemory::decommit_at`):
    /// they are charged no longer, given back or not.
    pub(super) fn decommit(&self, va: u64, len: u64) -> bool {
        let Some(dropped) = self.committed.with(|table| table.decommit(va, len)) else {
            self.uncharge(va, len);
            return self.discard_own(va, len);
        };
        self.drop_frames(dropped);
        true
    }

    /// The committed pages outside the chunks that [va, va + len)
    /// reaches are committed no longer (a decommit below 4 GiB, a region
    /// released).
    pub(super) fn uncharge(&self, va: u64, len: u64) {
        // (Not while the table is in use: `unmap_range` is called on the
        // way out of a chunk's release too, where nothing is charged.)
        let Ok(mut table) = self.committed.table.try_borrow_mut() else { return };
        let before = counts(&table);
        table.uncharge(va, len);
        moved(before, counts(&table));
    }

    /// The pages of [va, va + len) are committed (`GuestMemory::
    /// commit_at`): those not charged are charged. False when a piece
    /// above 4 GiB committed again would pass the machine's memory, as a
    /// new piece there (`commit`); below 4 GiB a commit is counted and
    /// never refused (as before it was counted: the touch finds out).
    pub(super) fn commit_again(&self, va: u64, len: u64) -> bool {
        let (pages, in_chunk) = {
            let table = self.committed.table.borrow();
            (table.uncharged(va, len), table.holds(va))
        };
        let limit = crate::memory().0 as u64 / PAGE;
        if in_chunk && charged_above() + pages > limit {
            log!("[mem] no memory to commit {len:#x} bytes at {va:#x} again: {} MiB of {} committed", charged_above() >> 8, limit >> 8);
            return false;
        }
        if pages != 0 {
            self.committed.with(|table| table.recommit(va, len));
        }
        true
    }

    /// What a discard or a decommit took out of the table goes: unmapped
    /// on every CPU (waiting for the readers of the frames, #2339), then
    /// handed back.
    fn drop_frames(&self, dropped: demand_zero::Dropped) {
        // Off every CPU's translations before the frames go.
        self.space.unmap_runs(&dropped.runs);
        self.give_back(dropped.frames);
        for (at, length) in dropped.edges {
            let made = self.committed.table.borrow().frame(at).is_some();
            if made && !self.write(at, &[0u8; PAGE as usize][..length as usize]) {
                log!("[mem] {length:#x} bytes at {at:#x} could not be zeroed");
            }
        }
    }

    /// `discard` of the program's own memory made by `fault_in` (below
    /// 4 GiB, mostly): its pages are freed, and made again, zeroed, when
    /// touched. Only a range that is the program's to use and holds no
    /// image, no view of a file (pages filled from it when touched) and
    /// no committed chunk or window of one; a page there that is
    /// another's (a section's) or a guard page is written with zeros, as
    /// before.
    fn discard_own(&self, va: u64, len: u64) -> bool {
        let Some(end) = va.checked_add(len) else { return false };
        if len == 0 || end > self.user_end() || !demand_zero::covered(&self.reserved.borrow(), va, end) {
            return false;
        }
        if self.committed.table.borrow().overlaps(va, end) {
            return false;
        }
        let in_shared_pages = {
            let shared = self.shared_pages.borrow();
            let overlaps = shared.range(..end).next_back().is_some_and(|(&start, (pages, _))| start + pages.len() as u64 > va);
            overlaps
        };
        if in_shared_pages {
            return false;
        }
        let zeros = [0u8; PAGE as usize];
        let (first, last, edges) = demand_zero::whole_pages(va, end);
        // The parts of pages at the ends: written, where there is a page.
        for (at, length) in edges {
            if self.space.is_mapped(at) && !self.space.write(at, &zeros[..length as usize]) {
                log!("[mem] {length:#x} bytes at {at:#x} could not be zeroed");
            }
        }
        if first < last {
            let mut kept = Vec::new();
            let freed = self.space.drop_private(first, last, &mut kept);
            for page in kept {
                self.space.write(page, &zeros);
            }
            if freed != 0 {
                let activity = TAKEN.load(Ordering::Relaxed) + GIVEN_BACK.load(Ordering::Relaxed) + FREED_LOW.load(Ordering::Relaxed);
                FREED_LOW.fetch_add(freed as u64, Ordering::Relaxed);
                report_if_moved(activity);
            }
        }
        true
    }
}
