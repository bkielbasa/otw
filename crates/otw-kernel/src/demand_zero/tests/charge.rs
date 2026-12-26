//! The commit charge tells a decommit from a discard (#2341), as Windows
//! counts it (windows-oracle `reset2340.c`, run 51922485213, the COUNT
//! lines kept in otw-win32-core's testdata/reset2340-windows.txt: a block
//! committed is charged whole before a page of it is touched; reset,
//! discarded or offered it stays charged; half of it decommitted takes
//! half off, all of it all; committed again it is charged whole at once;
//! released nothing is left).

use super::*;

const BLOCK: u64 = 0x80_0000;
const PAGES: u64 = BLOCK / PAGE;

fn touch_all(table: &mut DemandZero, frames: &mut Frames) {
    for page in 0..PAGES {
        table.touch(HIGH + page * PAGE, || frames.take());
    }
}

#[test]
fn the_charge_follows_windows_through_a_blocks_life() {
    let mut frames = Frames::new();
    let mut table = DemandZero::new(free);
    // "committed: process charge +8/8 ... in the working set 0/8"
    assert!(table.commit(HIGH, BLOCK, None));
    assert_eq!((table.usage().charged, table.usage().present), (PAGES, 0));
    // "touched: +8/8 ... 8/8"
    touch_all(&mut table, &mut frames);
    assert_eq!((table.usage().charged, table.usage().present), (PAGES, PAGES));
    // "discarded: +8/8 ... 0/8"
    let dropped = table.discard(HIGH, BLOCK).unwrap();
    assert_eq!(dropped.frames.len() as u64, PAGES);
    table.give_back(dropped.frames);
    assert_eq!((table.usage().charged, table.usage().present), (PAGES, 0));
    // "discarded, read: +8/8 ... 8/8"
    touch_all(&mut table, &mut frames);
    assert_eq!((table.usage().charged, table.usage().present), (PAGES, PAGES));
    // "half decommitted: +4/8 ... 4/8"
    let dropped = table.decommit(HIGH, BLOCK / 2).unwrap();
    table.give_back(dropped.frames);
    assert_eq!((table.usage().charged, table.usage().present), (PAGES / 2, PAGES / 2));
    // "decommitted: +0/8 ... 0/8"
    let dropped = table.decommit(HIGH, BLOCK).unwrap();
    table.give_back(dropped.frames);
    assert_eq!((table.usage().charged, table.usage().present), (0, 0));
    // "committed again: +8/8 ... 0/8"
    assert_eq!(table.uncharged(HIGH, BLOCK), PAGES);
    assert_eq!(table.recommit(HIGH, BLOCK), PAGES);
    assert_eq!((table.usage().charged, table.usage().present), (PAGES, 0));
    // "committed again, read: +8/8 ... 8/8"
    touch_all(&mut table, &mut frames);
    assert_eq!((table.usage().charged, table.usage().present), (PAGES, PAGES));
    // "released: +0/8"
    let released = table.release(HIGH).unwrap();
    table.give_back(released.frames);
    assert_eq!((table.usage().charged, table.usage().present), (0, 0));
}

#[test]
fn a_discard_of_decommitted_pages_and_a_decommit_of_discarded_ones() {
    let mut frames = Frames::new();
    let mut table = DemandZero::new(free);
    assert!(table.commit(HIGH, 0x8000, Some(LOW)));
    table.touch(HIGH + 0x1000, || frames.take());
    // Discarded, then decommitted: the charge goes once, at the decommit.
    let dropped = table.discard(HIGH, 0x4000).unwrap();
    assert_eq!(dropped.frames.len(), 1);
    table.give_back(dropped.frames);
    assert_eq!(table.usage().charged, 8);
    assert_eq!(table.decommit(HIGH, 0x4000).unwrap(), Dropped::default());
    assert_eq!(table.usage().charged, 4);
    // A discard of decommitted pages changes nothing.
    assert_eq!(table.discard(HIGH, 0x8000).unwrap(), Dropped::default());
    assert_eq!(table.usage().charged, 4);
    // Through the alias neither is done (the caller writes zeros).
    assert_eq!(table.decommit(LOW, 0x1000), None);
    assert_eq!(table.usage().charged, 4);
}

#[test]
fn a_recommit_charges_the_decommitted_pages_it_reaches_once() {
    let mut frames = Frames::new();
    let mut table = DemandZero::new(free);
    assert!(table.commit(HIGH, 0x10000, None));
    table.decommit(HIGH + 0x4000, 0x8000).unwrap();
    assert_eq!(table.usage().charged, 8);
    // Committed pages cost a commit nothing more.
    assert_eq!(table.uncharged(HIGH, 0x4000), 0);
    assert_eq!(table.recommit(HIGH, 0x4000), 0);
    // A range reaching two of the decommitted pages, from the middle of
    // one to the middle of the next: whole pages are committed.
    assert_eq!(table.uncharged(HIGH + 0x4800, 0x1000), 2);
    assert_eq!(table.recommit(HIGH + 0x4800, 0x1000), 2);
    assert_eq!(table.usage().charged, 10);
    assert_eq!(table.recommit(HIGH + 0x4000, 0x2000), 0);
    // Touching them charges nothing more.
    table.touch(HIGH + 0x4000, || frames.take());
    assert_eq!(table.usage().charged, 10);
    // The rest, with committed pages around.
    assert_eq!(table.recommit(HIGH, 0x10000), 6);
    assert_eq!(table.usage().charged, 16);
    assert_eq!(table.uncharged(HIGH, 0x10000), 0);
}

#[test]
fn a_decommitted_page_touched_with_no_commit_is_charged_once() {
    let mut frames = Frames::new();
    let mut table = DemandZero::new(free);
    assert!(table.commit(HIGH, 0x4000, None));
    table.decommit(HIGH, 0x4000).unwrap();
    assert_eq!(table.usage().charged, 0);
    // (The subsystem leaves the piece mapped.)
    assert!(matches!(table.touch(HIGH + 0x1000, || frames.take()), Touch::Page { fresh: true, .. }));
    table.touch(HIGH + 0x1800, || frames.take());
    assert_eq!((table.usage().charged, table.usage().present), (1, 1));
    // The commit that follows charges the other three.
    assert_eq!(table.recommit(HIGH, 0x4000), 3);
    assert_eq!(table.usage().charged, 4);
    // A release takes off what is charged, however it came to be.
    table.decommit(HIGH + 0x3000, 0x1000).unwrap();
    let released = table.release(HIGH).unwrap();
    table.give_back(released.frames);
    assert_eq!(table.usage().charged, 0);
}

#[test]
fn a_recommit_spans_chunks_that_touch() {
    let mut table = DemandZero::new(free);
    assert!(table.commit(HIGH, 0x4000, None));
    assert!(table.commit(HIGH + 0x4000, 0x4000, Some(LOW)));
    table.decommit(HIGH + 0x2000, 0x4000).unwrap();
    assert_eq!(table.usage().charged, 4);
    assert_eq!(table.uncharged(HIGH, 0x8000), 4);
    assert_eq!(table.recommit(HIGH + 0x3000, 0x2000), 2);
    assert_eq!(table.recommit(HIGH, 0x8000), 2);
    assert_eq!(table.usage().charged, 8);
}

#[test]
fn committed_pages_outside_the_chunks_are_charged_once_and_taken_off() {
    let mut table = DemandZero::new(free);
    const AT: u64 = 0x2000_0000;
    // Below 4 GiB a commit holds no chunk: its pages are charged.
    assert_eq!(table.uncharged(AT, 0x10000), 16);
    assert_eq!(table.recommit(AT, 0x10000), 16);
    assert_eq!(table.usage(), Usage { charged: 16, ..Usage::default() });
    // Committed again (VirtualAlloc of committed pages): nothing more.
    assert_eq!(table.recommit(AT + 0x2000, 0x4000), 0);
    // A decommit of the middle, by whole pages reached.
    assert_eq!(table.uncharge(AT + 0x4000, 0x4000), 4);
    assert_eq!(table.uncharge(AT + 0x4000, 0x4000), 0);
    assert_eq!(table.usage().charged, 12);
    // A commit over the hole and past the end charges what was not.
    assert_eq!(table.uncharged(AT + 0x3000, 0x10000), 4 + 3);
    assert_eq!(table.recommit(AT + 0x3000, 0x10000), 7);
    assert_eq!(table.usage().charged, 19);
    // The region released, whatever of it was committed.
    assert_eq!(table.uncharge(AT, 0x20000), 19);
    assert_eq!(table.usage(), Usage::default());
    // No frame of the table's is ever behind them.
    assert!(!table.holds(AT));
    assert_eq!(table.discard(AT, 0x1000), None);
    assert!(freed().is_empty());
}

#[test]
fn a_range_partly_in_a_chunk_or_in_an_alias_is_not_charged() {
    let mut table = DemandZero::new(free);
    assert!(table.commit(HIGH, 0x4000, Some(LOW)));
    table.decommit(HIGH, 0x4000).unwrap();
    assert_eq!(table.usage().charged, 0);
    // Past the chunk's end, and the alias (the same memory, charged at
    // the chunk's address).
    assert_eq!(table.uncharged(HIGH + 0x2000, 0x4000), 0);
    assert_eq!(table.recommit(HIGH + 0x2000, 0x4000), 0);
    assert_eq!(table.recommit(LOW, 0x4000), 0);
    assert_eq!(table.recommit(LOW - 0x1000, 0x2000), 0);
    assert_eq!(table.usage().charged, 0);
    // No bytes, and a range past the end of all addresses.
    assert_eq!(table.recommit(0x2000_0000, 0), 0);
    assert_eq!(table.recommit(u64::MAX - 0xFFF, 0x2000), 0);
    assert_eq!(table.uncharge(u64::MAX - 0xFFF, 0x2000), 0);
    assert_eq!(table.usage(), Usage::default());
}

#[test]
fn a_chunk_committed_over_plain_pages_takes_their_charge_over() {
    let mut table = DemandZero::new(free);
    assert_eq!(table.recommit(HIGH, 0x4000), 4);
    assert!(table.commit(HIGH, 0x8000, None));
    assert_eq!(table.usage().charged, 8);
    let released = table.release(HIGH).unwrap();
    table.give_back(released.frames);
    assert_eq!(table.usage().charged, 0);
}

#[test]
fn clearing_the_table_takes_every_charge_off() {
    let mut frames = Frames::new();
    let mut table = DemandZero::new(free);
    assert!(table.commit(HIGH, 0x4000, None));
    table.touch(HIGH, || frames.take());
    table.decommit(HIGH + 0x2000, 0x1000).unwrap();
    assert_eq!(table.recommit(0x2000_0000, 0x3000), 3);
    assert_eq!(table.usage().charged, 3 + 3);
    table.clear();
    assert_eq!(table.usage(), Usage { charged: 0, present: 0, zeroed: 1, given_back: 1 });
    // And it starts again from nothing.
    assert_eq!(table.recommit(0x2000_0000, 0x3000), 3);
    assert_eq!(table.usage().charged, 3);
}
