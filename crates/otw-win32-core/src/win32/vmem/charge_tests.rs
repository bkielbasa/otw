//! What VirtualAlloc and VirtualFree tell the memory under them of
//! commits and decommits (#2341), so that the kernel's commit charge is
//! Windows' (windows-oracle `reset2340.c`, the COUNT lines of
//! testdata/reset2340-windows.txt: a commit charges, a decommit takes the
//! charge off, a commit after it charges again, a release takes it off).

use super::*;

/// An address space that records what it is told.
#[derive(Default)]
pub(super) struct Counting {
    next: u32,
    /// Whether memory can be given back.
    pub gives: bool,
    /// Whether the machine's memory is committed already.
    pub full: bool,
    /// `commit_at`, `map_shared`, `decommit_at`, `discard_at` and `unmap`
    /// as they were asked: (address, length).
    pub committed: Vec<(u64, u64)>,
    pub pieces: Vec<(u64, u64)>,
    pub decommitted: Vec<(u64, u64)>,
    pub discarded: Vec<(u64, u64)>,
    pub unmapped: Vec<(u64, u64)>,
    /// Bytes written (zeros, where memory is not given back).
    pub written: usize,
}

impl Counting {
    pub fn new(gives: bool) -> Self {
        Self { next: 0x7000_0000, gives, ..Self::default() }
    }
}

impl GuestMemory for Counting {
    fn read_bytes(&mut self, _va: u32, len: usize) -> Option<Vec<u8>> {
        Some(vec![0; len])
    }
    fn write_bytes(&mut self, _va: u32, bytes: &[u8]) -> Option<()> {
        self.written += bytes.len();
        Some(())
    }
    fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
        Some(())
    }
    fn write_bytes_at(&mut self, _va: u64, bytes: &[u8]) -> Option<()> {
        self.written += bytes.len();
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
    fn unmap(&mut self, va: u32, size: u32) -> bool {
        self.unmapped.push((u64::from(va), u64::from(size)));
        true
    }
    fn map_shared(&mut self, va: u64, size: u64, _alias: Option<u32>) -> bool {
        self.pieces.push((va, size));
        !self.full
    }
    fn discard_at(&mut self, va: u64, len: usize) -> bool {
        self.discarded.push((va, len as u64));
        self.gives
    }
    fn decommit_at(&mut self, va: u64, len: usize) -> bool {
        self.decommitted.push((va, len as u64));
        self.gives
    }
    fn commit_at(&mut self, va: u64, len: u64) -> bool {
        self.committed.push((va, len));
        !self.full
    }
}

#[test]
fn a_commit_below_4_gib_is_told_and_a_reservation_is_not() {
    let ctx = ApiContext::default();
    let mut space = Counting::new(true);
    let base = alloc(&ctx, &mut space, 0, 0x10_0000, MEM_RESERVE, 0x04).unwrap();
    assert!(space.committed.is_empty(), "reserved: nothing charged");
    // Pages committed inside it, from the middle of a page.
    assert_eq!(alloc(&ctx, &mut space, base + 0x1_0800, 0x1000, MEM_COMMIT, 0x04), Ok(base + 0x1_0000));
    assert_eq!(space.committed, [(u64::from(base) + 0x1_0000, 0x2000)]);
    // Reserved and committed at once: the whole region.
    let whole = alloc(&ctx, &mut space, 0, 0x2_0000, MEM_RESERVE | MEM_COMMIT, 0x04).unwrap();
    assert_eq!(space.committed[1..], [(u64::from(whole), 0x2_0000)]);
    // Never a new piece (those are above 4 GiB), nothing given back.
    assert!(space.pieces.is_empty() && space.decommitted.is_empty() && space.discarded.is_empty());
}

#[test]
fn a_commit_below_4_gib_is_counted_and_never_refused() {
    let ctx = ApiContext::default();
    let mut space = Counting::new(true);
    space.full = true;
    let base = alloc(&ctx, &mut space, 0, 0x1_0000, MEM_RESERVE | MEM_COMMIT, 0x04).unwrap();
    assert_eq!(query(&ctx, &mut space, base)[4], MEM_COMMIT);
    assert_eq!(space.committed, [(u64::from(base), 0x1_0000)]);
}

#[test]
fn a_decommit_below_4_gib_is_a_decommit_and_not_a_discard() {
    let ctx = ApiContext::default();
    let mut space = Counting::new(true);
    let base = alloc(&ctx, &mut space, 0, 0x10_0000, MEM_RESERVE, 0x04).unwrap();
    alloc(&ctx, &mut space, base + 0x1_0000, 3 * PAGE, MEM_COMMIT, 0x04).unwrap();
    alloc(&ctx, &mut space, base + 0x8_0000, PAGE, MEM_COMMIT, 0x04).unwrap();
    assert_eq!(free(&ctx, &mut space, base, 0, MEM_DECOMMIT), Ok(()));
    // The committed runs, each once.
    assert_eq!(space.decommitted, [(u64::from(base) + 0x1_0000, 3 * u64::from(PAGE)), (u64::from(base) + 0x8_0000, u64::from(PAGE))]);
    assert!(space.discarded.is_empty(), "a discard would keep the charge");
    assert_eq!(space.written, 0);
    // Decommitted again: nothing is committed there, nothing told.
    assert_eq!(free(&ctx, &mut space, base, 0, MEM_DECOMMIT), Ok(()));
    assert_eq!(space.decommitted.len(), 2);
    // Committed again: told again (the kernel charges it again).
    space.committed.clear();
    alloc(&ctx, &mut space, base + 0x1_0000, PAGE, MEM_COMMIT, 0x04).unwrap();
    assert_eq!(space.committed, [(u64::from(base) + 0x1_0000, u64::from(PAGE))]);
}

#[test]
fn a_decommit_of_memory_that_cannot_be_given_back_is_told_and_writes_zeros() {
    let ctx = ApiContext::default();
    let mut space = Counting::new(false);
    let base = alloc(&ctx, &mut space, 0, 0x1_0000, MEM_RESERVE | MEM_COMMIT, 0x04).unwrap();
    space.written = 0;
    assert_eq!(free(&ctx, &mut space, base + PAGE, 2 * PAGE, MEM_DECOMMIT), Ok(()));
    // (The charge goes all the same.)
    assert_eq!(space.decommitted, [(u64::from(base + PAGE), 2 * u64::from(PAGE))]);
    assert_eq!(space.written, 2 * PAGE as usize);
}

#[test]
fn a_release_below_4_gib_unmaps_the_region_whole() {
    // (The kernel takes the charge of everything committed in a range
    // it unmaps.)
    let ctx = ApiContext::default();
    let mut space = Counting::new(true);
    let base = alloc(&ctx, &mut space, 0, 0x4_0000, MEM_RESERVE | MEM_COMMIT, 0x04).unwrap();
    assert_eq!(free(&ctx, &mut space, base, 0, MEM_RELEASE), Ok(()));
    assert_eq!(space.unmapped, [(u64::from(base), 0x4_0000)]);
    assert!(space.decommitted.is_empty());
}

#[test]
fn memory_with_no_decommit_of_its_own_is_given_back_as_a_discard() {
    // (The test runner's CPUs: `decommit_at` is `discard_at` there.)
    #[derive(Default)]
    struct Plain(Vec<(u64, usize)>);
    impl GuestMemory for Plain {
        fn read_bytes(&mut self, _va: u32, len: usize) -> Option<Vec<u8>> {
            Some(vec![0; len])
        }
        fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
            Some(())
        }
        fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
            Some(())
        }
        fn discard_at(&mut self, va: u64, len: usize) -> bool {
            self.0.push((va, len));
            true
        }
    }
    let mut plain = Plain::default();
    assert!(plain.decommit_at(0x5000, 0x2000));
    assert_eq!(plain.decommit_pages_at(0x9000, 0x1000), Some(()));
    assert_eq!(plain.0, [(0x5000, 0x2000), (0x9000, 0x1000)]);
    // And every commit is taken.
    assert!(plain.commit_at(0x5000, 0x2000));
}
