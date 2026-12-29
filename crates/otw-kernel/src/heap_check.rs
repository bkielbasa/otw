//! What a heap that checks (`Heap::start_checks`, a kernel built with
//! `OTW_HEAP_CHECK=1`) does with free memory (#2715): every free block is
//! filled with [`FREED`] but its header, and looked at when it is given out
//! again. A block written after it was freed (a page still mapped
//! somewhere, a pointer kept too long, a stack that ran over its end into
//! free memory) and one freed twice are found where they are, not by what
//! breaks later somewhere else.

/// What free memory holds.
pub const FREED: u64 = 0xF4EE_F4EE_F4EE_F4EE;
/// What the words after the header hold in a block just given out, so that
/// one freed untouched is not taken for one freed twice.
const TAKEN: u64 = 0xA110_CA7E_A110_CA7E;
/// The free block's header, which the heap writes itself.
const HEADER: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// Written after it was freed; the words from the first one changed.
    Written([u64; 4]),
    /// Freed while it was free.
    FreedTwice,
}

/// A free block that is not as it was left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Damage {
    pub block: usize,
    pub size: usize,
    /// Where in the block.
    pub offset: usize,
    pub how: How,
}

/// The words of [block + from, block + size).
unsafe fn words<'a>(block: *mut u8, from: usize, size: usize) -> &'a mut [u64] {
    core::slice::from_raw_parts_mut(block.add(from) as *mut u64, size.saturating_sub(from) / 8)
}

/// `size` bytes at `block` are free from now on.
///
/// # Safety
/// They are the heap's, aligned to 16.
pub unsafe fn fill(block: *mut u8, size: usize) {
    words(block, HEADER, size).fill(FREED);
}

/// A free block at `block` became part of the one before it: its header is
/// free memory like the rest.
///
/// # Safety
/// As [`fill`].
pub unsafe fn forget_header(block: *mut u8) {
    words(block, 0, HEADER).fill(FREED);
}

/// Before the block is filled: whether it is free already.
///
/// # Safety
/// As [`fill`].
pub unsafe fn freeing(block: *mut u8, size: usize) -> Option<Damage> {
    // (A block with no more than two words after its header says too little.)
    let twice = size >= 48 && words(block, HEADER, 48).iter().all(|&word| word == FREED);
    twice.then_some(Damage { block: block as usize, size, offset: 0, how: How::FreedTwice })
}

/// The free block at `block` is given out: whether something wrote to it.
///
/// # Safety
/// As [`fill`].
pub unsafe fn taking(block: *mut u8, size: usize) -> Option<Damage> {
    let free = words(block, HEADER, size);
    let changed = free.iter().position(|&word| word != FREED).map(|at| {
        let mut found = [0; 4];
        for (to, from) in found.iter_mut().zip(&free[at..]) {
            *to = *from;
        }
        Damage { block: block as usize, size, offset: HEADER + at * 8, how: How::Written(found) }
    });
    words(block, HEADER, size.min(48)).fill(TAKEN);
    changed
}

#[cfg(test)]
mod tests {
    use super::super::heap::{Heap, PAGE};
    use super::*;
    use core::alloc::Layout;

    fn heap(bytes: usize) -> (Heap, Vec<u128>) {
        let mut memory = vec![0u128; bytes / 16];
        let mut heap = Heap::new();
        unsafe {
            heap.add_region(memory.as_mut_ptr() as usize, bytes / 2);
            // (A block on a small list, too.)
            let small = layout(64, 8);
            let block = heap.alloc(small);
            heap.dealloc(block, small);
            heap.start_checks();
            heap.add_region(memory.as_mut_ptr() as usize + bytes / 2, bytes / 2);
        }
        (heap, memory)
    }

    fn layout(size: usize, align: usize) -> Layout {
        Layout::from_size_align(size, align).unwrap()
    }

    #[test]
    fn a_heap_used_as_it_should_be_finds_nothing() {
        let (mut heap, _memory) = heap(4 << 20);
        let mut taken: Vec<(*mut u8, Layout)> = Vec::new();
        for n in 0..6000usize {
            let l = layout([1, 16, 48, 100, 1024, 4096, 5000, 70_000][n % 8], [8, 16, 4096][n % 3]);
            let p = unsafe { heap.alloc(l) };
            assert_eq!(heap.take_damage(), None, "taking block {n}");
            if !p.is_null() {
                // Some used, some freed as they came.
                if n % 2 == 0 {
                    unsafe { p.write_bytes(n as u8, l.size()) };
                }
                taken.push((p, l));
            }
            if n % 5 != 0 && !taken.is_empty() {
                let (p, l) = taken.swap_remove(n * 7919 % taken.len());
                unsafe { heap.dealloc(p, l) };
                assert_eq!(heap.take_damage(), None, "freeing at {n}");
            }
        }
    }

    #[test]
    fn a_block_written_after_it_was_freed_is_found_when_it_is_given_out() {
        for (l, at) in [(layout(PAGE, PAGE), 0x238), (layout(200, 8), 40), (layout(300_000, 16), 262_144)] {
            let (mut heap, _memory) = heap(1 << 20);
            let p = unsafe { heap.alloc(l) };
            unsafe {
                heap.dealloc(p, l);
                (p.add(at) as *mut u64).write(0x7000_b8ed);
            }
            assert_eq!(heap.take_damage(), None);
            assert_eq!(unsafe { heap.alloc(l) }, p);
            let damage = heap.take_damage().expect("found");
            assert_eq!((damage.block, damage.offset), (p as usize, at));
            assert_eq!(damage.how, How::Written([0x7000_b8ed, FREED, FREED, FREED]));
            assert_eq!(heap.take_damage(), None, "said once");
        }
    }

    #[test]
    fn a_block_freed_twice_is_found_and_stays_free_once() {
        for l in [layout(PAGE, PAGE), layout(64, 8), layout(5000, 16)] {
            let (mut heap, _memory) = heap(1 << 20);
            let p = unsafe { heap.alloc(l) };
            unsafe { heap.dealloc(p, l) };
            let free = heap.free_bytes();
            unsafe { heap.dealloc(p, l) };
            let damage = heap.take_damage().expect("found");
            assert_eq!((damage.block, damage.how), (p as usize, How::FreedTwice));
            assert_eq!(heap.free_bytes(), free, "not on the list a second time");
        }
    }
}
