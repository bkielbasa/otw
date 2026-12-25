//! Decommitted memory goes back to the host (#2208): VirtualFree's
//! MEM_DECOMMIT, below 4 GiB and above, gives the committed pages back
//! through `discard_at` instead of writing zeros over them (which made
//! every page of the range resident on the host, touched or not).

use super::*;

/// An address space that gives memory back: what was given back, and
/// how many bytes were written.
#[derive(Default)]
struct Giving {
    next: u32,
    discarded: Vec<(u64, usize)>,
    written: usize,
}

impl GuestMemory for Giving {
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
    fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
        let at = self.next.max(preferred);
        self.next = at + size;
        Some(at)
    }
    fn map_exact(&mut self, _va: u32, _size: u32) -> bool {
        true
    }
    fn map_shared(&mut self, _va: u64, _size: u64, _alias: Option<u32>) -> bool {
        true
    }
    fn discard_at(&mut self, va: u64, len: usize) -> bool {
        self.discarded.push((va, len));
        true
    }
}

#[test]
fn a_decommit_gives_back_the_committed_pages_and_writes_nothing() {
    let ctx = ApiContext::default();
    let mut space = Giving { next: 0x7000_0000, ..Giving::default() };
    let base = alloc(&ctx, &mut space, 0, 0x100_0000, MEM_RESERVE, 0x04).unwrap();
    alloc(&ctx, &mut space, base + 0x1_0000, 3 * PAGE, MEM_COMMIT, 0x04).unwrap();
    alloc(&ctx, &mut space, base + 0x8_0000, PAGE, MEM_COMMIT, 0x04).unwrap();
    space.written = 0;
    // PartitionAlloc's decommit of a whole super page.
    assert_eq!(free(&ctx, &mut space, base, 0, MEM_DECOMMIT), Ok(()));
    assert_eq!(space.discarded, vec![(u64::from(base) + 0x1_0000, 3 * PAGE as usize), (u64::from(base) + 0x8_0000, PAGE as usize)]);
    assert_eq!(space.written, 0, "no page written");
    assert_eq!(query(&ctx, &mut space, base + 0x1_0000)[4], MEM_RESERVE);
}

#[test]
fn a_decommit_above_4_gib_gives_back_its_committed_pieces() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut space = Giving { next: 0x7000_0000, ..Giving::default() };
    // A V8 cage: 4 GiB reserved, two stretches committed.
    let base = reserve_high(&ctx, &mut space, 0, 4 << 30, MEM_RESERVE, 0x04).unwrap();
    commit_high(&ctx, &mut space, base + 0x100_0000, 0x4_0000).unwrap();
    commit_high(&ctx, &mut space, base + 0x9000_0000, 0x1_0000).unwrap();
    decommit_high(&ctx, &mut space, base, 0);
    assert_eq!(space.discarded, vec![(base + 0x100_0000, 0x4_0000), (base + 0x9000_0000, 0x1_0000)]);
    assert_eq!(space.written, 0);
    // Committed again, the pieces are there (they read as zeros).
    assert_eq!(commit_high(&ctx, &mut space, base + 0x100_0000, 0x1000), Ok(base + 0x100_0000));
}
