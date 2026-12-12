//! The kernel heap: OTW's allocator (`otw_vm::kernel::heap`: small blocks
//! on lists by size, the rest first fit in address order) under a lock.
//! Regions come from the firmware's memory map.

use core::alloc::{GlobalAlloc, Layout};

use core::sync::atomic::{AtomicU64, Ordering};

use crate::sync::{Guard, SpinLock};

pub struct Heap(SpinLock<otw_vm::kernel::heap::Heap>);

/// Allocations and frees, and how many of them found the lock taken
/// (OTW_PROFILE's report, #382).
static CALLS: AtomicU64 = AtomicU64::new(0);
static CONTENDED: AtomicU64 = AtomicU64::new(0);

/// A sample of the allocations (one in `SAMPLE_EVERY`), by the kernel work
/// they were made for and their size (OTW_PROFILE, #390).
static SITES: otw_vm::kernel::heap::Sites = otw_vm::kernel::heap::Sites::new();
pub const SAMPLE_EVERY: u64 = 8;
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

/// The sampled allocations since the last call: (tag, size class,
/// count), the most first; and how many did not fit the table.
pub fn take_sites() -> (alloc::vec::Vec<(usize, usize, u64)>, u64) {
    SITES.take()
}

/// Allocations and frees since the last call, and how many waited.
pub fn take_counts() -> (u64, u64) {
    (CALLS.swap(0, Ordering::Relaxed), CONTENDED.swap(0, Ordering::Relaxed))
}

impl Heap {
    pub const fn new() -> Self {
        Self(SpinLock::uncounted(otw_vm::kernel::heap::Heap::new()))
    }

    /// Hand memory to the heap.
    pub unsafe fn add_region(&self, start: usize, size: usize) {
        self.0.lock().add_region(start, size);
    }

    pub fn total(&self) -> usize {
        self.0.lock().total()
    }

    pub fn free_bytes(&self) -> usize {
        self.0.lock().free_bytes()
    }

    /// The lock, counted; an allocation of `size` bytes (0: a free) is
    /// sampled for OTW_PROFILE.
    fn take(&self, size: usize) -> Guard<'_, otw_vm::kernel::heap::Heap> {
        let guard = match self.0.try_lock() {
            Some(guard) => guard,
            None => {
                CONTENDED.fetch_add(1, Ordering::Relaxed);
                self.0.lock()
            }
        };
        CALLS.fetch_add(1, Ordering::Relaxed);
        // Every `SAMPLE_EVERY`th allocation, counted apart from the frees
        // (one count of both, taken every 8th, fell on the same kind each
        // time in code that allocates and frees in a fixed pattern).
        if size != 0 && crate::profile::on() && ALLOCATIONS.fetch_add(1, Ordering::Relaxed) % SAMPLE_EVERY == 0 {
            SITES.record(crate::sched::sample_current().2, size);
        }
        guard
    }

    /// Blocks on the address-ordered free list (OTW_PROFILE).
    pub fn free_blocks(&self) -> usize {
        self.0.lock().free_blocks()
    }
}

unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        self.take(layout.size().max(1)).alloc(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        self.take(0).dealloc(ptr, layout)
    }
}
