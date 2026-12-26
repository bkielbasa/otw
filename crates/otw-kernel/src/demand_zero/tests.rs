//! Tests of the table of committed memory made when touched (#2284): no
//! frame until a page is touched, each frame zeroed once, a discard hands
//! the frames back and the pages read as zeros again, both addresses of a
//! chunk find one frame, and the commit charge.

use super::*;
use ::std::cell::RefCell;

mod charge;

::std::thread_local! {
    /// The frames handed back (each test runs on a thread of its own).
    static FREED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

fn free(frame: u64) {
    FREED.with(|freed| freed.borrow_mut().push(frame));
}

fn freed() -> Vec<u64> {
    let mut frames = FREED.with(|freed| freed.borrow().clone());
    frames.sort_unstable();
    frames
}

/// Where frames come from: each a new "physical" address, counted.
struct Frames {
    next: u64,
    left: u64,
}

impl Frames {
    fn new() -> Self {
        Self { next: 0x10_0000, left: u64::MAX }
    }

    fn take(&mut self) -> Option<u64> {
        if self.left == 0 {
            return None;
        }
        self.left -= 1;
        self.next += PAGE;
        Some(self.next)
    }
}

/// The frame of a touch that found one.
fn frame_of(touch: Touch) -> u64 {
    match touch {
        Touch::Page { frame, .. } => frame,
        other => panic!("no frame: {other:?}"),
    }
}

const HIGH: u64 = 0x10_0000_0000;
const LOW: u64 = 0x4000_0000;
const GIB: u64 = 1 << 30;

#[test]
fn a_commit_takes_no_frame_and_a_touch_takes_one_zeroed_once() {
    let mut frames = Frames::new();
    let mut table = DemandZero::new(free);
    // A piece of a V8 cage.
    assert!(table.commit(HIGH, GIB, None));
    assert_eq!(table.usage(), Usage { charged: GIB / PAGE, present: 0, zeroed: 0, given_back: 0 });
    // (Mapped whole, the commit zeroed every frame, and its decommit
    // every frame again.)
    let whole = 2 * (GIB / PAGE);
    let first = table.touch(HIGH + 0x5123, || frames.take());
    assert_eq!(first, Touch::Page { frame: 0x10_1000, access: PageAccess::ReadWrite, fresh: true });
    // The same page again: its frame, not a new one.
    assert_eq!(table.touch(HIGH + 0x5FFF, || frames.take()), Touch::Page { frame: 0x10_1000, access: PageAccess::ReadWrite, fresh: false });
    assert_eq!(table.frame(HIGH + 0x5000), Some(0x10_1000));
    assert_eq!(table.frame(HIGH + 0x6000), None);
    for page in [0x6000, 0x7000, GIB - PAGE] {
        assert!(matches!(table.touch(HIGH + page, || frames.take()), Touch::Page { fresh: true, .. }));
    }
    assert_eq!(table.usage(), Usage { charged: GIB / PAGE, present: 4, zeroed: 4, given_back: 0 });
    let dropped = table.discard(HIGH, GIB).unwrap();
    table.give_back(dropped.frames);
    // Four frames zeroed for the commit, the touches and the decommit.
    assert_eq!(table.usage().zeroed, 4);
    assert!(table.usage().zeroed < whole);
}

#[test]
fn an_address_in_no_chunk_is_elsewhere() {
    let mut frames = Frames::new();
    let mut table = DemandZero::new(free);
    assert!(table.commit(HIGH, 0x4000, Some(LOW)));
    for address in [HIGH - 1, HIGH + 0x4000, LOW - 1, LOW + 0x4000, 0] {
        assert_eq!(table.touch(address, || frames.take()), Touch::Elsewhere, "{address:#x}");
        assert!(!table.holds(address));
    }
    assert!(table.holds(HIGH + 0x3FFF) && table.holds(LOW + 0x3FFF));
    assert_eq!(table.usage().zeroed, 0);
}

#[test]
fn a_range_overlaps_a_chunk_or_its_alias() {
    let mut table = DemandZero::new(free);
    assert!(!table.overlaps(0, u64::MAX));
    assert!(table.commit(HIGH, 0x4000, Some(LOW)));
    assert!(table.commit(HIGH + GIB, 0x4000, Some(LOW - 0x10000)));
    for (start, end, overlaps) in [
        (HIGH, HIGH + 1, true),
        (HIGH + 0x3FFF, HIGH + 0x8000, true),
        (HIGH - 0x1000, HIGH, false),
        (HIGH + 0x4000, HIGH + GIB, false),
        (HIGH + 0x4000, HIGH + GIB + 1, true),
        (LOW + 0x3000, LOW + 0x3001, true),
        (LOW + 0x4000, LOW + 0x5000, false),
        (LOW - 0x10000, LOW - 0xFFFF, true),
        (LOW - 0xC000, LOW, false),
        (0x1000, LOW - 0x10000, false),
        (0x1000, HIGH, true),
        (0, u64::MAX, true),
    ] {
        assert_eq!(table.overlaps(start, end), overlaps, "{start:#x}..{end:#x}");
    }
}

#[test]
fn a_commit_is_whole_pages_and_overlaps_no_other() {
    let mut table = DemandZero::new(free);
    assert!(!table.commit(HIGH + 1, 0x1000, None));
    assert!(!table.commit(HIGH, 0x1001, None));
    assert!(!table.commit(HIGH, 0, None));
    assert!(!table.commit(u64::MAX & !0xFFF, 0x2000, None));
    assert!(table.commit(HIGH, 0x4000, None));
    assert!(!table.commit(HIGH + 0x3000, 0x2000, None));
    assert!(!table.commit(HIGH - 0x1000, 0x2000, None));
    assert!(!table.commit(HIGH - 0x1000, 0x8000, None));
    assert!(table.commit(HIGH + 0x4000, 0x1000, None));
    assert!(table.commit(HIGH - 0x1000, 0x1000, None));
    assert_eq!(table.usage().charged, 6);
}

#[test]
fn the_alias_and_the_chunk_find_the_same_frame() {
    let mut frames = Frames::new();
    let mut table = DemandZero::new(free);
    assert!(table.commit(HIGH, 0x10000, Some(LOW)));
    // Touched below 4 GiB first (the subsystem writing a result there).
    let low = frame_of(table.touch(LOW + 0x2010, || frames.take()));
    assert_eq!(frame_of(table.touch(HIGH + 0x2FF0, || frames.take())), low);
    assert_eq!(table.frame(LOW + 0x2000), Some(low));
    // And the other way round.
    let high = frame_of(table.touch(HIGH + 0x9000, || frames.take()));
    assert_ne!(high, low);
    assert_eq!(table.touch(LOW + 0x9000, || frames.take()), Touch::Page { frame: high, access: PageAccess::ReadWrite, fresh: false });
    assert_eq!(table.usage().zeroed, 2);
}

#[test]
fn a_discard_takes_the_frames_out_and_the_pages_come_back_zeroed() {
    let mut frames = Frames::new();
    let mut table = DemandZero::new(free);
    assert!(table.commit(HIGH, 0x10000, Some(LOW)));
    let taken: Vec<u64> = [1u64, 2, 3, 7, 12].iter().map(|page| frame_of(table.touch(HIGH + page * PAGE, || frames.take()))).collect();
    // Pages 2 to 9: three frames (2, 3 and 7) in two runs, each at both
    // addresses.
    let dropped = table.discard(HIGH + 0x2000, 0x8000).unwrap();
    let mut runs = dropped.runs.clone();
    runs.sort_unstable();
    assert_eq!(runs, [(LOW + 0x2000, 0x2000), (LOW + 0x7000, 0x1000), (HIGH + 0x2000, 0x2000), (HIGH + 0x7000, 0x1000)]);
    assert!(dropped.edges.is_empty());
    let mut gone = dropped.frames.clone();
    gone.sort_unstable();
    assert_eq!(gone, [taken[1], taken[2], taken[3]]);
    // Not handed back before the kernel has unmapped them.
    assert!(freed().is_empty());
    assert_eq!(table.usage().present, 2);
    table.give_back(dropped.frames);
    assert_eq!(freed(), gone);
    assert_eq!(table.usage().given_back, 3);
    // The pages kept theirs.
    assert_eq!(table.frame(HIGH + 0x1000), Some(taken[0]));
    assert_eq!(table.frame(LOW + 0xC000), Some(taken[4]));
    // A page given back has none, and takes a new zeroed one when touched.
    assert_eq!(table.frame(HIGH + 0x3000), None);
    let again = table.touch(LOW + 0x3000, || frames.take());
    assert!(matches!(again, Touch::Page { fresh: true, .. }));
    assert!(!taken.contains(&frame_of(again)));
    // (A discard keeps the charge, #2341.)
    assert_eq!(table.usage(), Usage { charged: 16, present: 3, zeroed: 6, given_back: 3 });
}

#[test]
fn a_discard_of_untouched_pages_unmaps_and_frees_nothing() {
    let mut table = DemandZero::new(free);
    // A whole cage committed and decommitted, never touched.
    assert!(table.commit(HIGH, 8 * GIB, None));
    let dropped = table.discard(HIGH, 8 * GIB).unwrap();
    assert_eq!(dropped, Dropped::default());
    assert_eq!(table.usage(), Usage { charged: 8 * GIB / PAGE, ..Usage::default() });
    // Decommitted, it costs nothing.
    assert_eq!(table.decommit(HIGH, 8 * GIB).unwrap(), Dropped::default());
    assert_eq!(table.usage(), Usage::default());
}

#[test]
fn a_discard_outside_the_chunks_changes_nothing() {
    let mut frames = Frames::new();
    let mut table = DemandZero::new(free);
    assert!(table.commit(HIGH, 0x4000, Some(LOW)));
    assert!(table.commit(HIGH + 0x8000, 0x4000, None));
    table.touch(HIGH + 0x1000, || frames.take());
    let before = table.usage();
    // Past the chunk's end, over the hole between two, before the first,
    // nowhere, and through the alias (the caller writes zeros there).
    assert_eq!(table.discard(HIGH, 0x5000), None);
    assert_eq!(table.discard(HIGH, 0xC000), None);
    assert_eq!(table.discard(HIGH - 0x1000, 0x2000), None);
    assert_eq!(table.discard(0x7000_0000, 0x1000), None);
    assert_eq!(table.discard(LOW, 0x4000), None);
    assert_eq!(table.discard(u64::MAX - 0xFFF, 0x2000), None);
    assert_eq!(table.usage(), before);
    assert_eq!(table.frame(HIGH + 0x1000), Some(0x10_1000));
}

#[test]
fn a_discard_spans_chunks_that_touch() {
    let mut frames = Frames::new();
    let mut table = DemandZero::new(free);
    assert!(table.commit(HIGH, 0x4000, None));
    assert!(table.commit(HIGH + 0x4000, 0x4000, Some(LOW)));
    let first = frame_of(table.touch(HIGH + 0x3000, || frames.take()));
    let second = frame_of(table.touch(HIGH + 0x4000, || frames.take()));
    let dropped = table.discard(HIGH + 0x2000, 0x4000).unwrap();
    let mut runs = dropped.runs.clone();
    runs.sort_unstable();
    assert_eq!(runs, [(LOW, 0x1000), (HIGH + 0x3000, 0x1000), (HIGH + 0x4000, 0x1000)]);
    let mut gone = dropped.frames;
    gone.sort_unstable();
    assert_eq!(gone, [first, second]);
    assert_eq!(table.usage().charged, 8);
}

#[test]
fn a_range_that_covers_pages_in_part_leaves_them_as_edges() {
    let mut frames = Frames::new();
    let mut table = DemandZero::new(free);
    assert!(table.commit(HIGH, 0x10000, None));
    for page in 0..6 {
        table.touch(HIGH + page * PAGE, || frames.take());
    }
    // From the middle of page 1 to the middle of page 4: pages 2 and 3
    // go whole.
    let dropped = table.discard(HIGH + 0x1800, 0x3000).unwrap();
    assert_eq!(dropped.runs, [(HIGH + 0x2000, 0x2000)]);
    assert_eq!(dropped.edges, [(HIGH + 0x1800, 0x800), (HIGH + 0x4000, 0x800)]);
    assert_eq!(dropped.frames.len(), 2);
    assert!(table.frame(HIGH + 0x1000).is_some() && table.frame(HIGH + 0x4000).is_some());
    // Inside one page: no page goes.
    let dropped = table.discard(HIGH + 0x5100, 0x200).unwrap();
    assert_eq!(dropped, Dropped { runs: Vec::new(), frames: Vec::new(), edges: vec![(HIGH + 0x5100, 0x200)] });
    assert!(table.frame(HIGH + 0x5000).is_some());
    // Up to a page's end from its middle.
    let dropped = table.discard(HIGH + 0x5100, 0xF00).unwrap();
    assert_eq!(dropped.edges, [(HIGH + 0x5100, 0xF00)]);
    assert!(dropped.frames.is_empty());
    // Nothing of a range of no bytes.
    assert_eq!(table.discard(HIGH + 0x5000, 0), Some(Dropped::default()));
}

#[test]
fn the_charge_is_the_pages_committed_less_those_decommitted_and_not_touched_since() {
    let mut frames = Frames::new();
    let mut table = DemandZero::new(free);
    assert!(table.commit(HIGH, 0x10000, None));
    assert_eq!(table.usage().charged, 16);
    table.touch(HIGH, || frames.take());
    // A touch of a committed page charges nothing more.
    assert_eq!(table.usage().charged, 16);
    let dropped = table.decommit(HIGH, 0x8000).unwrap();
    table.give_back(dropped.frames);
    assert_eq!(table.usage().charged, 8);
    // The same pages decommitted twice are taken off once.
    let dropped = table.decommit(HIGH, 0xC000).unwrap();
    assert!(dropped.frames.is_empty());
    assert_eq!(table.usage().charged, 4);
    // Touched again: charged again, once.
    table.touch(HIGH + 0x2000, || frames.take());
    table.touch(HIGH + 0x2800, || frames.take());
    assert_eq!(table.usage().charged, 5);
    // The release takes off what is still charged.
    let released = table.release(HIGH).unwrap();
    assert_eq!(released.size, 0x10000);
    assert_eq!(released.frames.len(), 1);
    table.give_back(released.frames);
    assert_eq!(table.usage(), Usage { charged: 0, present: 0, zeroed: 2, given_back: 2 });
}

#[test]
fn a_release_takes_the_chunk_and_its_alias_out() {
    let mut frames = Frames::new();
    let mut table = DemandZero::new(free);
    assert!(table.commit(HIGH, 0x4000, Some(LOW)));
    assert!(table.commit(HIGH + 0x4000, 0x4000, None));
    let frame = frame_of(table.touch(LOW + 0x1000, || frames.take()));
    assert_eq!(table.release(HIGH + 0x1000), None, "only at a chunk's start");
    assert_eq!(table.release(LOW), None);
    assert_eq!(table.release(HIGH), Some(Released { size: 0x4000, alias: Some(LOW), frames: vec![frame] }));
    assert!(!table.holds(HIGH) && !table.holds(LOW + 0x1000));
    assert!(table.holds(HIGH + 0x4000));
    // The range can be committed again, from nothing.
    assert!(table.commit(HIGH, 0x4000, Some(LOW)));
    assert_eq!(table.frame(LOW + 0x1000), None);
}

#[test]
fn rights_given_before_a_page_is_touched_come_with_its_frame() {
    let mut frames = Frames::new();
    let mut table = DemandZero::new(free);
    assert!(table.commit(HIGH, 0x10000, Some(LOW)));
    // A guard page and a read-only stretch, none touched yet.
    table.set_access(HIGH + 0x3000, 0x1000, PageAccess::NoAccess);
    table.set_access(HIGH + 0x8000, 0x4000, PageAccess::ReadOnly);
    let access = |touch: Touch| match touch {
        Touch::Page { access, .. } => access,
        other => panic!("no frame: {other:?}"),
    };
    assert_eq!(access(table.touch(HIGH + 0x2000, || frames.take())), PageAccess::ReadWrite);
    assert_eq!(access(table.touch(HIGH + 0x3000, || frames.take())), PageAccess::NoAccess);
    assert_eq!(access(table.touch(HIGH + 0x4000, || frames.take())), PageAccess::ReadWrite);
    assert_eq!(access(table.touch(HIGH + 0xBFFF, || frames.take())), PageAccess::ReadOnly);
    assert_eq!(access(table.touch(HIGH + 0xC000, || frames.take())), PageAccess::ReadWrite);
    // The subsystem's way in below 4 GiB is not the program's.
    assert_eq!(access(table.touch(LOW + 0x3000, || frames.take())), PageAccess::ReadWrite);
    // A discard keeps them (DiscardVirtualMemory leaves the protection).
    let dropped = table.discard(HIGH, 0x10000).unwrap();
    table.give_back(dropped.frames);
    assert_eq!(access(table.touch(HIGH + 0x3000, || frames.take())), PageAccess::NoAccess);
    // Given back (the guard page hit, a decommit's `guard::forget`).
    table.set_access(HIGH + 0x3000, 0x1000, PageAccess::ReadWrite);
    table.set_access(HIGH + 0x9000, 0x1000, PageAccess::ReadWrite);
    assert_eq!(access(table.touch(HIGH + 0x3000, || frames.take())), PageAccess::ReadWrite);
    assert_eq!(access(table.touch(HIGH + 0x8000, || frames.take())), PageAccess::ReadOnly);
    assert_eq!(access(table.touch(HIGH + 0x9000, || frames.take())), PageAccess::ReadWrite);
    assert_eq!(access(table.touch(HIGH + 0xA000, || frames.take())), PageAccess::ReadOnly);
    // Rights over more than the chunk reach only its pages.
    table.set_access(HIGH - 0x10000, 0x40000, PageAccess::NoAccess);
    assert_eq!(access(table.touch(HIGH, || frames.take())), PageAccess::NoAccess);
    assert_eq!(access(table.touch(HIGH + 0xF000, || frames.take())), PageAccess::NoAccess);
}

#[test]
fn a_touch_without_memory_left_takes_nothing() {
    let mut frames = Frames::new();
    frames.left = 1;
    let mut table = DemandZero::new(free);
    assert!(table.commit(HIGH, 0x4000, None));
    assert!(matches!(table.touch(HIGH, || frames.take()), Touch::Page { .. }));
    assert_eq!(table.touch(HIGH + 0x1000, || frames.take()), Touch::NoMemory);
    assert_eq!(table.frame(HIGH + 0x1000), None);
    assert_eq!(table.usage(), Usage { charged: 4, present: 1, zeroed: 1, given_back: 0 });
    // Memory again: the page is made.
    frames.left = 1;
    assert!(matches!(table.touch(HIGH + 0x1000, || frames.take()), Touch::Page { fresh: true, .. }));
}

#[test]
fn a_table_dropped_hands_every_frame_back() {
    let mut frames = Frames::new();
    let mut table = DemandZero::new(free);
    assert!(table.commit(HIGH, 0x4000, Some(LOW)));
    assert!(table.commit(HIGH + GIB, 0x4000, None));
    let mut taken = vec![
        frame_of(table.touch(HIGH, || frames.take())),
        frame_of(table.touch(LOW + 0x3000, || frames.take())),
        frame_of(table.touch(HIGH + GIB + 0x1000, || frames.take())),
    ];
    taken.sort_unstable();
    drop(table);
    assert_eq!(freed(), taken);
}

#[test]
fn clearing_the_table_leaves_it_empty_and_usable() {
    let mut frames = Frames::new();
    let mut table = DemandZero::new(free);
    assert!(table.commit(HIGH, 0x4000, None));
    let frame = frame_of(table.touch(HIGH, || frames.take()));
    table.clear();
    assert_eq!(freed(), [frame]);
    assert_eq!(table.usage(), Usage { charged: 0, present: 0, zeroed: 1, given_back: 1 });
    assert!(!table.holds(HIGH));
    assert!(table.commit(HIGH, 0x4000, None));
}

#[test]
fn a_range_is_covered_when_the_ranges_leave_no_hole_in_it() {
    // As a runner keeps them: unordered, some twice, some overlapping.
    let ranges = [(0x5000, 0x8000), (0x1000, 0x3000), (0x3000, 0x5000), (0x1000, 0x3000), (0x7000, 0x9000), (0xA000, 0xB000)];
    assert!(covered(&ranges, 0x1000, 0x9000));
    assert!(covered(&ranges, 0x2800, 0x7800));
    assert!(covered(&ranges, 0xA000, 0xB000));
    assert!(!covered(&ranges, 0x1000, 0x9001));
    assert!(!covered(&ranges, 0x0FFF, 0x2000));
    assert!(!covered(&ranges, 0x8000, 0xB000), "the hole at 0x9000");
    assert!(!covered(&ranges, 0xC000, 0xD000));
    assert!(!covered(&[], 0x1000, 0x2000));
    // No bytes: nothing to cover.
    assert!(covered(&[], 0x1000, 0x1000));
}

#[test]
fn a_range_gives_its_whole_pages_and_leaves_the_parts_at_its_ends() {
    // (va, end) → first, last, edges.
    assert_eq!(whole_pages(0x4000, 0x8000), (0x4000, 0x8000, vec![]));
    assert_eq!(whole_pages(0x4800, 0x8000), (0x5000, 0x8000, vec![(0x4800, 0x800)]));
    assert_eq!(whole_pages(0x4000, 0x7FFF), (0x4000, 0x7000, vec![(0x7000, 0xFFF)]));
    assert_eq!(whole_pages(0x4001, 0x8001), (0x5000, 0x8000, vec![(0x4001, 0xFFF), (0x8000, 1)]));
    // Two parts of neighbouring pages, no whole page.
    assert_eq!(whole_pages(0x4800, 0x5800), (0x5000, 0x5000, vec![(0x4800, 0x800), (0x5000, 0x800)]));
    // Inside one page.
    assert_eq!(whole_pages(0x4100, 0x4300), (0x5000, 0x5000, vec![(0x4100, 0x200)]));
    assert_eq!(whole_pages(0x4100, 0x5000), (0x5000, 0x5000, vec![(0x4100, 0xF00)]));
    // No bytes.
    assert_eq!(whole_pages(0x4000, 0x4000), (0x4000, 0x4000, vec![]));
    assert_eq!(whole_pages(0x4100, 0x4100), (0x5000, 0x5000, vec![]));
    for (va, end) in [(0x4000u64, 0x8000u64), (0x4800, 0x8000), (0x4001, 0x8001), (0x4800, 0x5800), (0x4100, 0x4300)] {
        let (first, last, edges) = whole_pages(va, end);
        let bytes: u64 = (last - first) + edges.iter().map(|&(_, length)| length).sum::<u64>();
        assert_eq!(bytes, end - va, "{va:#x}..{end:#x}: every byte once");
        assert!(edges.iter().all(|&(at, length)| length < PAGE && at / PAGE == (at + length - 1) / PAGE));
    }
}

#[test]
fn ranges_split_join_and_count() {
    let mut ranges: Ranges<u8> = Ranges::new();
    ranges.set(10, 20, Some(1));
    ranges.set(20, 30, Some(1));
    assert_eq!(ranges.runs.len(), 1, "neighbours with one value are one run");
    ranges.set(14, 16, Some(2));
    assert_eq!((ranges.get(13), ranges.get(14), ranges.get(15), ranges.get(16)), (Some(1), Some(2), Some(2), Some(1)));
    assert_eq!(ranges.runs.len(), 3);
    assert_eq!(ranges.held(0, 100), 20);
    assert_eq!(ranges.held(12, 18), 6);
    ranges.set(12, 18, None);
    assert_eq!(ranges.held(0, 100), 14);
    assert_eq!((ranges.get(11), ranges.get(12), ranges.get(17), ranges.get(18)), (Some(1), None, None, Some(1)));
    assert_eq!((ranges.get(9), ranges.get(29), ranges.get(30)), (None, Some(1), None));
    // Filled again with the neighbours' value: one run.
    ranges.set(12, 18, Some(1));
    assert_eq!(ranges.runs.len(), 1);
    assert_eq!(ranges.held(10, 30), 20);
    ranges.set(5, 5, Some(3));
    assert_eq!(ranges.get(5), None);
}
