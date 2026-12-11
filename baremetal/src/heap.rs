//! The kernel heap: OTW's allocator (`otw_vm::kernel::heap`: small blocks
//! on lists by size, the rest first fit in address order) under a lock.
//! Regions come from the firmware's memory map.

use core::alloc::{GlobalAlloc, Layout};

use crate::sync::SpinLock;

pub struct Heap(SpinLock<otw_vm::kernel::heap::Heap>);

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

    /// Blocks on the address-ordered free list (OTW_PROFILE).
    pub fn free_blocks(&self) -> usize {
        self.0.lock().free_blocks()
    }
}

unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        self.0.lock().alloc(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        self.0.lock().dealloc(ptr, layout)
    }
}
