//! A program's committed memory, made when first touched and given back when decommitted (#2284): the frames, the page tables and the counts around `otw_vm::kernel::demand_zero`.
//!
//! A commit above 4 GiB (`GuestMemory::map_shared`) holds no frame; the
//! page fault and the kernel's own reads and writes of the program's
//! memory both come through `Runner::fault_in`, which takes a zeroed
//! frame for the page then and maps it at the address touched (the
//! chunk's own, or its window below 4 GiB). A decommit, a discard and a
//! release (`discard_at`, `unmap_shared`) unmap the frames on every CPU
//! and hand them back to the heap. Below 4 GiB a program's memory was
//! made when touched already; a decommit there now frees its pages too
//! instead of writing zeros over them.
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
static TAKEN: AtomicU64 = AtomicU64::new(0);
static GIVEN_BACK: AtomicU64 = AtomicU64::new(0);
/// A program's own pages below 4 GiB freed by a decommit or a discard.
static FREED_LOW: AtomicU64 = AtomicU64::new(0);

/// A line in the log each time this many more frames were taken or given
/// back (64 MiB).
const REPORT_EVERY: u64 = 0x4000;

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
        "OTW kernel: [mem] committed memory made when touched: {} MiB charged, {} MiB held; so far {} MiB taken, {} MiB given back, {} MiB of decommitted pages below 4 GiB freed (heap: {} MiB free); {} unmaps waited for a reader of the frames (#2339)",
        charged >> 8,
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

fn moved(before: Usage, after: Usage) {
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
        let before = table.usage();
        let result = change(&mut table);
        moved(before, table.usage());
        result
    }
}

impl Drop for Committed {
    fn drop(&mut self) {
        // (The process's page tables are gone or go with it, and none of
        // its threads runs. A table a given-up thread was stopped in the
        // middle of stays as it is, with its frames.)
        let Ok(mut table) = self.table.try_borrow_mut() else { return };
        let before = table.usage();
        table.clear();
        let usage = table.usage();
        moved(before, usage);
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
        if CHARGED.load(Ordering::Relaxed) + size / PAGE > limit {
            log!("[mem] no memory to commit {size:#x} bytes at {va:#x}: {} MiB of {} committed", CHARGED.load(Ordering::Relaxed) >> 8, limit >> 8);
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
    /// (`GuestMemory::discard_at`: a decommit, DiscardVirtualMemory).
    /// False where this cannot be done (nothing is changed then, and the
    /// caller writes zeros).
    pub(super) fn discard(&self, va: u64, len: u64) -> bool {
        let Some(dropped) = self.committed.with(|table| table.discard(va, len)) else {
            return self.discard_own(va, len);
        };
        // Off every CPU's translations before the frames go.
        self.space.unmap_runs(&dropped.runs);
        self.give_back(dropped.frames);
        for (at, length) in dropped.edges {
            let made = self.committed.table.borrow().frame(at).is_some();
            if made && !self.write(at, &[0u8; PAGE as usize][..length as usize]) {
                log!("[mem] {length:#x} bytes at {at:#x} could not be zeroed");
            }
        }
        true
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
