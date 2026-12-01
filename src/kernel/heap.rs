//! The bare-metal kernel's heap, without its lock (the kernel wraps it in
//! one): small blocks and pages on a free list per size, everything else
//! first fit over a list of free blocks kept in address order, merged with
//! their neighbours when freed.
//!
//! Small blocks and pages have lists of their own because a process that
//! ends frees everything the kernel kept for it at once: tens of thousands
//! of small blocks (the names of its imports, its handles, its windows'
//! state) and a page for every 4 KiB of its memory. Put back in address
//! order, each free walked a free list of thousands of blocks: ending one
//! of Firefox's processes took seconds, every CPU's allocations waited
//! behind it, and Firefox (which waits for its child processes to end)
//! stayed up long after its window closed. On a list of its size a block
//! is taken and given back at once.
//!
//! A block on a size's list keeps that size. When the address-ordered
//! list cannot serve a request, all of them are given back to it (sorted
//! and merged in one pass) and the request is tried once more.

use core::alloc::Layout;
use core::ptr::null_mut;

/// A free block's header, at its start.
struct Free {
    size: usize,
    next: *mut Free,
}

const MIN_BLOCK: usize = core::mem::size_of::<Free>();
const ALIGN: usize = 16;
/// Blocks up to this size (rounded up to `ALIGN`) are small.
pub const SMALL_MAX: usize = 1024;
/// A page: 4 KiB, aligned to its size (page tables, program memory).
pub const PAGE: usize = 4096;
/// The small sizes, `ALIGN` apart, then pages.
const CLASSES: usize = SMALL_MAX / ALIGN + 1;
const PAGE_CLASS: usize = CLASSES - 1;
/// A list that is empty is refilled with this much at a time (so the
/// address-ordered list is searched once per several blocks).
const REFILL: usize = 4096;
const PAGE_REFILL: usize = 16 * PAGE;

pub struct Heap {
    /// Free blocks in address order.
    head: *mut Free,
    /// Free blocks of each small size (`ALIGN` apart, from `ALIGN`), and
    /// free pages.
    small: [*mut Free; CLASSES],
    /// Bytes on those lists.
    small_bytes: usize,
    total: usize,
}

unsafe impl Send for Heap {}

/// The size a request takes, and its list if it has one (a small block,
/// a page).
fn sizes(layout: Layout) -> (usize, Option<usize>) {
    let size = (layout.size().max(MIN_BLOCK) + ALIGN - 1) & !(ALIGN - 1);
    let class = if layout.align() <= ALIGN && size <= SMALL_MAX {
        Some(size / ALIGN - 1)
    } else if size == PAGE && layout.align() == PAGE {
        Some(PAGE_CLASS)
    } else {
        None
    };
    (size, class)
}

impl Heap {
    pub const fn new() -> Self {
        Self { head: null_mut(), small: [null_mut(); CLASSES], small_bytes: 0, total: 0 }
    }

    /// Hand memory to the heap.
    ///
    /// # Safety
    /// `start..start + size` must be memory nothing else uses, for good.
    pub unsafe fn add_region(&mut self, start: usize, size: usize) {
        let aligned = (start + ALIGN - 1) & !(ALIGN - 1);
        let Some(size) = size.checked_sub(aligned - start).map(|s| s & !(ALIGN - 1)) else { return };
        if size < MIN_BLOCK * 2 {
            return;
        }
        self.total += size;
        insert(&mut self.head, aligned as *mut Free, size);
    }

    pub fn total(&self) -> usize {
        self.total
    }

    /// Free bytes (the small lists' too).
    pub fn free_bytes(&self) -> usize {
        let mut sum = self.small_bytes;
        let mut block = self.head;
        while !block.is_null() {
            unsafe {
                sum += (*block).size;
                block = (*block).next;
            }
        }
        sum
    }

    /// Blocks on the address-ordered list.
    pub fn free_blocks(&self) -> usize {
        let mut n = 0;
        let mut block = self.head;
        while !block.is_null() {
            n += 1;
            block = unsafe { (*block).next };
        }
        n
    }

    /// # Safety
    /// As `GlobalAlloc::alloc`.
    pub unsafe fn alloc(&mut self, layout: Layout) -> *mut u8 {
        let (size, class) = sizes(layout);
        if let Some(class) = class {
            if self.small[class].is_null() {
                self.refill(class, size, layout.align().max(ALIGN));
            }
            let block = self.small[class];
            if !block.is_null() {
                self.small[class] = (*block).next;
                self.small_bytes -= size;
                return block as *mut u8;
            }
            return null_mut();
        }
        let align = layout.align().max(ALIGN);
        let found = first_fit(&mut self.head, size, align);
        if !found.is_null() || self.small_bytes == 0 {
            return found;
        }
        self.give_back_small();
        first_fit(&mut self.head, size, align)
    }

    /// # Safety
    /// As `GlobalAlloc::dealloc`.
    pub unsafe fn dealloc(&mut self, ptr: *mut u8, layout: Layout) {
        let (size, class) = sizes(layout);
        match class {
            Some(class) => {
                let block = ptr as *mut Free;
                (*block).size = size;
                (*block).next = self.small[class];
                self.small[class] = block;
                self.small_bytes += size;
            }
            None => insert(&mut self.head, ptr as *mut Free, size),
        }
    }

    /// Put blocks of `size` (list `class`, aligned to `align`) on their
    /// list: a refill's worth from the first free block one fits in, or as
    /// many as it holds.
    unsafe fn refill(&mut self, class: usize, size: usize, align: usize) {
        let count = ((if class == PAGE_CLASS { PAGE_REFILL } else { REFILL }) / size).max(1);
        let (mut chunk, mut got) = first_fit_up_to(&mut self.head, size, count, align);
        if chunk.is_null() {
            if self.small_bytes == 0 {
                return;
            }
            self.give_back_small();
            (chunk, got) = first_fit_up_to(&mut self.head, size, count, align);
            if chunk.is_null() {
                return;
            }
        }
        for n in (0..got).rev() {
            let block = chunk.add(n * size) as *mut Free;
            (*block).size = size;
            (*block).next = self.small[class];
            self.small[class] = block;
        }
        self.small_bytes += got * size;
    }

    /// Every block on a size's list back on the address-ordered list:
    /// gathered into one list, sorted by address, and merged into it in
    /// one pass (block by block, each would walk the list).
    unsafe fn give_back_small(&mut self) {
        let mut all: *mut Free = null_mut();
        for class in 0..CLASSES {
            let mut block = core::mem::replace(&mut self.small[class], null_mut());
            while !block.is_null() {
                let next = (*block).next;
                (*block).next = all;
                all = block;
                block = next;
            }
        }
        self.small_bytes = 0;
        self.head = merge(self.head, sort(all));
    }
}

/// Sort a list of free blocks by address (merge sort; nothing allocated).
unsafe fn sort(list: *mut Free) -> *mut Free {
    if list.is_null() || (*list).next.is_null() {
        return list;
    }
    // Split in halves: `slow` ends at the middle.
    let mut slow = list;
    let mut fast = (*list).next;
    while !fast.is_null() && !(*fast).next.is_null() {
        slow = (*slow).next;
        fast = (*(*fast).next).next;
    }
    let second = (*slow).next;
    (*slow).next = null_mut();
    let (mut a, mut b) = (sort(list), sort(second));
    // Join the sorted halves.
    let mut head: *mut Free = null_mut();
    let mut tail: *mut Free = null_mut();
    while !a.is_null() || !b.is_null() {
        let take_a = b.is_null() || (!a.is_null() && (a as usize) < b as usize);
        let block = if take_a { a } else { b };
        if take_a {
            a = (*a).next;
        } else {
            b = (*b).next;
        }
        (*block).next = null_mut();
        if tail.is_null() {
            head = block;
        } else {
            (*tail).next = block;
        }
        tail = block;
    }
    head
}

/// Merge two address-ordered lists into one, joining neighbours.
unsafe fn merge(mut a: *mut Free, mut b: *mut Free) -> *mut Free {
    let mut head: *mut Free = null_mut();
    let mut tail: *mut Free = null_mut();
    while !a.is_null() || !b.is_null() {
        let take_a = b.is_null() || (!a.is_null() && (a as usize) < b as usize);
        let block = if take_a { a } else { b };
        if take_a {
            a = (*a).next;
        } else {
            b = (*b).next;
        }
        if !tail.is_null() && tail as usize + (*tail).size == block as usize {
            (*tail).size += (*block).size;
            continue;
        }
        (*block).next = null_mut();
        if tail.is_null() {
            head = block;
        } else {
            (*tail).next = block;
        }
        tail = block;
    }
    head
}

impl Default for Heap {
    fn default() -> Self {
        Self::new()
    }
}

/// Take `size` bytes aligned to `align` from the first free block they fit.
unsafe fn first_fit(head: &mut *mut Free, size: usize, align: usize) -> *mut u8 {
    first_fit_up_to(head, size, 1, align).0
}

/// Take `count` blocks of `size` bytes in a row (or as many as the first
/// free block one fits in holds, at least one), aligned to `align`: where
/// they start, and how many.
unsafe fn first_fit_up_to(head: &mut *mut Free, size: usize, count: usize, align: usize) -> (*mut u8, usize) {
    let mut previous: *mut Free = null_mut();
    let mut current = *head;
    while !current.is_null() {
        let start = current as usize;
        let end = start + (*current).size;
        let mut at = (start + align - 1) & !(align - 1);
        // The gap before an aligned block must be able to stay free.
        if at != start && at - start < MIN_BLOCK {
            at = (start + MIN_BLOCK + align - 1) & !(align - 1);
        }
        if at + size <= end {
            let got = ((end - at) / size).min(count);
            let taken = got * size;
            let next = (*current).next;
            // Unlink, then give back the pieces before and after.
            if previous.is_null() {
                *head = next;
            } else {
                (*previous).next = next;
            }
            if at > start {
                insert(head, start as *mut Free, at - start);
            }
            let tail = end - (at + taken);
            if tail >= MIN_BLOCK {
                insert(head, (at + taken) as *mut Free, tail);
            }
            // (A tail too small to keep stays with the allocation, which
            // `dealloc` cannot know about: it is lost, 16 bytes at most.)
            return (at as *mut u8, got);
        }
        previous = current;
        current = (*current).next;
    }
    (null_mut(), 0)
}

/// Insert a free block in address order, merging with its neighbours.
unsafe fn insert(head: &mut *mut Free, block: *mut Free, size: usize) {
    let mut previous: *mut Free = null_mut();
    let mut current = *head;
    while !current.is_null() && (current as usize) < block as usize {
        previous = current;
        current = (*current).next;
    }
    (*block).size = size;
    (*block).next = current;
    // Merge with the following block.
    if !current.is_null() && block as usize + size == current as usize {
        (*block).size += (*current).size;
        (*block).next = (*current).next;
    }
    if previous.is_null() {
        *head = block;
    } else if previous as usize + (*previous).size == block as usize {
        (*previous).size += (*block).size;
        (*previous).next = (*block).next;
    } else {
        (*previous).next = block;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A heap over `bytes` of host memory (kept alive by the returned Vec).
    fn heap(bytes: usize) -> (Heap, Vec<u128>) {
        let mut memory = vec![0u128; bytes / 16];
        let mut heap = Heap::new();
        unsafe { heap.add_region(memory.as_mut_ptr() as usize, bytes) };
        (heap, memory)
    }

    fn layout(size: usize, align: usize) -> Layout {
        Layout::from_size_align(size, align).unwrap()
    }

    #[test]
    fn freeing_many_small_blocks_leaves_the_ordered_list_short() {
        // Ending a process frees tens of thousands of small blocks at once;
        // each used to be put back in address order, walking a free list
        // those frees kept making longer (seconds for one of Firefox's
        // processes). Small blocks go on lists of their size instead.
        let (mut heap, _memory) = heap(16 << 20);
        let mut blocks = Vec::new();
        for n in 0..40_000 {
            let l = layout(16 + (n % 7) * 24, 8);
            blocks.push((unsafe { heap.alloc(l) }, l));
        }
        assert!(blocks.iter().all(|(p, _)| !p.is_null()));
        // Every other one first: the worst case for an address-ordered list.
        for (p, l) in blocks.iter().step_by(2).chain(blocks.iter().skip(1).step_by(2)) {
            unsafe { heap.dealloc(*p, *l) };
        }
        assert!(heap.free_blocks() < 8, "{} blocks on the ordered list", heap.free_blocks());
        assert_eq!(heap.free_bytes(), heap.total());
    }

    #[test]
    fn freeing_a_process_worth_of_pages_leaves_the_ordered_list_short() {
        // A process's memory and page tables are pages (4 KiB, aligned to
        // 4 KiB): ending Firefox's main process put a quarter of a million
        // of them back in address order, 5 s of one CPU.
        let (mut heap, _memory) = heap(64 << 20);
        let page = layout(PAGE, PAGE);
        let mut pages = Vec::new();
        for n in 0..8000 {
            pages.push(unsafe { heap.alloc(page) });
            // Small blocks in between, as a process's own are.
            if n % 3 == 0 {
                let _ = unsafe { heap.alloc(layout(48, 8)) };
            }
        }
        assert!(pages.iter().all(|p| !p.is_null() && *p as usize % PAGE == 0));
        let blocks = heap.free_blocks();
        for p in pages.iter().step_by(2).chain(pages.iter().skip(1).step_by(2)) {
            unsafe { heap.dealloc(*p, page) };
        }
        // None of them went on the ordered list (nothing walked it).
        assert_eq!(heap.free_blocks(), blocks);
        // The page freed last is the next one taken.
        let last = *pages.iter().skip(1).step_by(2).last().unwrap();
        assert_eq!(unsafe { heap.alloc(page) }, last);
    }

    #[test]
    fn giving_back_sorts_and_merges_the_blocks() {
        // Pages freed in any order, then a request only their memory can
        // serve: they go back to the ordered list as one block.
        let (mut heap, _memory) = heap(1 << 20);
        let page = layout(PAGE, PAGE);
        let mut pages = Vec::new();
        loop {
            let p = unsafe { heap.alloc(page) };
            if p.is_null() {
                break;
            }
            pages.push(p);
        }
        assert!(pages.len() > 200);
        // In a scrambled order.
        let n = pages.len();
        for i in 0..n {
            unsafe { heap.dealloc(pages[(i * 7919) % n], page) };
        }
        let free_before = heap.free_bytes();
        let big = unsafe { heap.alloc(layout(PAGE * (n - 2), 16)) };
        assert!(!big.is_null());
        unsafe { heap.dealloc(big, layout(PAGE * (n - 2), 16)) };
        assert_eq!(heap.free_bytes(), free_before);
        assert!(heap.free_blocks() <= 2, "{} blocks", heap.free_blocks());
    }

    #[test]
    fn a_small_block_freed_is_the_next_one_of_its_size() {
        let (mut heap, _memory) = heap(1 << 20);
        let l = layout(40, 8);
        let a = unsafe { heap.alloc(l) };
        unsafe { heap.dealloc(a, l) };
        assert_eq!(unsafe { heap.alloc(l) }, a);
        // Another size has blocks of its own.
        let other = unsafe { heap.alloc(layout(200, 8)) };
        assert_ne!(other, a);
    }

    #[test]
    fn blocks_do_not_overlap_and_keep_their_alignment() {
        let (mut heap, _memory) = heap(4 << 20);
        let mut taken: Vec<(usize, usize)> = Vec::new();
        for n in 0..3000usize {
            let size = [1, 8, 16, 24, 100, 1000, 1024, 1025, 5000, 70000][n % 10];
            let align = [8, 16, 64, 4096][n % 4];
            let p = unsafe { heap.alloc(layout(size, align)) } as usize;
            if p == 0 {
                continue;
            }
            assert_eq!(p % align, 0, "size {size} align {align}");
            taken.push((p, size));
        }
        taken.sort();
        for pair in taken.windows(2) {
            assert!(pair[0].0 + pair[0].1 <= pair[1].0, "{pair:x?} overlap");
        }
    }

    #[test]
    fn big_requests_get_the_memory_small_lists_hold() {
        // Small blocks keep their size, until a request nothing else can
        // serve: then they go back to the ordered list (merged) and the
        // request is tried again.
        let (mut heap, _memory) = heap(1 << 20);
        let l = layout(64, 8);
        let mut blocks = Vec::new();
        loop {
            let p = unsafe { heap.alloc(l) };
            if p.is_null() {
                break;
            }
            blocks.push(p);
        }
        assert!(blocks.len() > 10_000);
        for p in blocks {
            unsafe { heap.dealloc(p, l) };
        }
        let big = unsafe { heap.alloc(layout(512 << 10, 16)) };
        assert!(!big.is_null());
        unsafe { heap.dealloc(big, layout(512 << 10, 16)) };
        assert_eq!(heap.free_bytes(), heap.total());
        assert_eq!(heap.free_blocks(), 1);
    }

    #[test]
    fn a_small_request_with_little_memory_left_takes_what_there_is() {
        // Too little for a whole refill: one block is carved.
        let (mut heap, _memory) = heap(4096);
        let big = unsafe { heap.alloc(layout(3800, 16)) };
        assert!(!big.is_null());
        assert!(!unsafe { heap.alloc(layout(100, 8)) }.is_null());
    }
}
