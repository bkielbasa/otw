//! The kernel heap: OTW's allocator (`otw_vm::kernel::heap`: small blocks
//! on lists by size, the rest first fit in address order) under a lock.
//! Regions come from the firmware's memory map.

use core::alloc::{GlobalAlloc, Layout};

use core::sync::atomic::{AtomicU64, Ordering};

use crate::sync::{Guard, SpinLock};

pub struct Heap(SpinLock<otw_vm::kernel::heap::Heap>);

/// A kernel built with `OTW_HEAP_CHECK=1` looks at its free memory
/// (`otw_vm::kernel::heap_check`, #2715).
pub const CHECKS: bool = option_env!("OTW_HEAP_CHECK").is_some();

/// Damage logged so far: the first says most, and each logs a line.
static REPORTED: AtomicU64 = AtomicU64::new(0);

/// Free memory was not as it was left: logged (the lock given back), with
/// the task that came upon it.
fn report(damage: Option<otw_vm::kernel::heap_check::Damage>) {
    let Some(damage) = damage else { return };
    if REPORTED.fetch_add(1, Ordering::Relaxed) < 40 {
        let (_, task, _, _) = crate::sched::sample_current();
        crate::log!("OTW kernel: BUG: [heap] {damage:x?}, found by task {task} (process {:#x})", crate::sched::charged().1);
    }
}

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

    /// Look at the free memory from now on, in a kernel built to.
    ///
    /// # Safety
    /// The firmware's stack and memory are no longer used.
    pub unsafe fn start_checks(&self) {
        if CHECKS {
            self.0.lock().start_checks();
            crate::log!("OTW kernel: [heap] OTW_HEAP_CHECK: free memory is filled and looked at when it is given out");
        }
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

    /// Whether some task is in the middle of an allocation or a free (its
    /// lock's holds are not counted per task): a task the timer finds in
    /// OTW's code is not stopped then (#572).
    pub fn busy(&self) -> bool {
        self.0.is_locked()
    }

    /// Blocks on the address-ordered free list (OTW_PROFILE).
    pub fn free_blocks(&self) -> usize {
        self.0.lock().free_blocks()
    }
}

// Never inlined (#422): every `Box`, `Vec` and `String` that is made or
// dropped calls these through `__rust_alloc` and `__rust_dealloc`, and
// with fat LTO, LLVM inlined them, lock, counters and all, at about
// 50,000 such places in the ARM64 kernel: 5.2 MB of its 18.4. (Shared
// generics hid it: the drops and grows of `String` and `Vec` were then
// one copy each, so the heap went into a few places.) A call per
// allocation costs nothing next to the lock it takes.
unsafe impl GlobalAlloc for Heap {
    #[inline(never)]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if CHECKS {
            let (block, damage) = {
                let mut heap = self.take(layout.size().max(1));
                (heap.alloc(layout), heap.take_damage())
            };
            report(damage);
            return block;
        }
        self.take(layout.size().max(1)).alloc(layout)
    }

    #[inline(never)]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if CHECKS {
            let damage = {
                let mut heap = self.take(0);
                heap.dealloc(ptr, layout);
                heap.take_damage()
            };
            return report(damage);
        }
        self.take(0).dealloc(ptr, layout)
    }
}
