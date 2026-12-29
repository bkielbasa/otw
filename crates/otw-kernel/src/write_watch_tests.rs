//! The table of written pages by itself (#2571).

use super::*;

const LOW: u64 = 0x50_0000;
const HIGH: u64 = 0x3_4000_0000;

fn all(watch: &mut WriteWatch, start: u64, size: u64) -> Vec<u64> {
    watch.pages(start, size, usize::MAX, false).iter().map(|page| (page - start) / PAGE).collect()
}

#[test]
fn pages_written_are_reported_in_order_until_reset() {
    let mut watch = WriteWatch::default();
    assert!(watch.free(LOW), "nothing watched: nothing to see");
    assert!(watch.watch(LOW, 0x10000));
    assert!(!watch.free(LOW + 0x4000));
    watch.store(LOW + 0x4123);
    watch.note(LOW + 0x1FFF, 2);
    watch.note(LOW + 0x7800, 0);
    assert!(watch.free(LOW + 0x4000));
    assert_eq!(all(&mut watch, LOW, 0x10000), [1, 2, 4]);
    // As many as there is room for, and only those reset.
    assert_eq!(watch.pages(LOW, 0x10000, 2, true), [LOW + 0x1000, LOW + 0x2000]);
    assert!(!watch.free(LOW + 0x1000));
    assert_eq!(all(&mut watch, LOW, 0x10000), [4]);
    // The page a range starts or ends in, whole.
    assert_eq!(watch.pages(LOW + 0x4800, 1, 9, false), [LOW + 0x4000]);
    assert_eq!(watch.pages(LOW + 0x3FFF, 2, 9, false), [LOW + 0x4000]);
    assert!(watch.pages(LOW + 0x5000, 0x1000, 9, false).is_empty());
    watch.pages(LOW + 0x4FFF, 1, usize::MAX, true);
    assert!(all(&mut watch, LOW, 0x10000).is_empty());
}

#[test]
fn a_reset_takes_its_own_pages_alone_across_words() {
    let mut watch = WriteWatch::default();
    assert!(watch.watch(LOW, 200 * PAGE));
    watch.note(LOW, 200 * PAGE);
    assert_eq!(watch.pages(LOW + 3 * PAGE, 190 * PAGE, usize::MAX, true).len(), 190);
    assert_eq!(all(&mut watch, LOW, 200 * PAGE), [0, 1, 2, 193, 194, 195, 196, 197, 198, 199]);
    watch.pages(LOW, 200 * PAGE, usize::MAX, true);
    assert!(watch.written.0.is_empty(), "no word is kept for pages not written");
}

#[test]
fn a_page_first_read_is_made_and_counts_once() {
    let mut watch = WriteWatch::default();
    assert!(watch.watch(LOW, 0x4000));
    watch.load(LOW + 0x1000);
    assert_eq!(watch.pages(LOW, 0x4000, 9, true), [LOW + 0x1000]);
    watch.load(LOW + 0x1000);
    assert!(all(&mut watch, LOW, 0x4000).is_empty(), "there already");
    assert!(!watch.free(LOW + 0x1000), "a write of it is still to be seen");
}

#[test]
fn contents_given_up_are_not_written_unless_the_protection_changed() {
    let mut watch = WriteWatch::default();
    assert!(watch.watch(LOW, 0x4000));
    watch.note(LOW, 0x4000);
    watch.keep(LOW + 0x1000, 0x1000);
    watch.lose(LOW + 0x1000, 0x2000);
    assert_eq!(all(&mut watch, LOW, 0x4000), [0, 1, 3]);
    // Made again when read.
    watch.load(LOW + 0x2000);
    assert_eq!(all(&mut watch, LOW, 0x4000), [0, 1, 2, 3]);
    // After a reset nothing is kept; a page not written is not either.
    watch.pages(LOW, 0x4000, usize::MAX, true);
    watch.keep(LOW, 0x4000);
    watch.store(LOW + 0x1000);
    watch.lose(LOW, 0x4000);
    assert!(all(&mut watch, LOW, 0x4000).is_empty());
}

#[test]
fn ranges_are_watched_once_and_forgotten_whole() {
    let mut watch = WriteWatch::default();
    assert!(watch.watch(LOW, 0x10000));
    assert!(!watch.watch(LOW + 0x8000, 0x10000), "watched already");
    assert!(!watch.watch(LOW + 0x10800, 0x1000) && !watch.watch(HIGH, 0), "whole pages");
    assert!(watch.watch(LOW + 0x10000, 0x10000), "beside it");
    assert!(watch.overlaps(LOW + 0x1F000, 0x10000) && !watch.overlaps(LOW + 0x20000, 0x10000));
    watch.note(LOW, 0x20000);
    watch.keep(LOW, 0x20000);
    watch.forget(LOW);
    assert_eq!(all(&mut watch, LOW, 0x20000), (16..32).collect::<Vec<u64>>());
    assert!(watch.free(LOW), "not watched any more");
    // The address used again: nothing written.
    assert!(watch.watch(LOW, 0x10000));
    assert!(!watch.free(LOW));
    watch.forget(LOW);
    watch.forget(LOW + 0x10000);
    assert!(watch.is_empty() && watch.written.0.is_empty() && watch.kept.0.is_empty() && watch.present.0.is_empty());
}

#[test]
fn memory_above_4_gib_is_the_same_page_at_its_alias() {
    let mut watch = WriteWatch::default();
    assert!(watch.watch(HIGH, 0x40_0000_0000));
    watch.alias(0x4000_0000, 0x10000, HIGH + 0x2_0000_0000);
    watch.alias(0x7000_0000, 0x10000, 0x1234_0000);
    assert!(watch.free(0x7000_0000), "an alias of memory not watched");
    assert!(watch.overlaps(0x4000_F000, 0x1000) && !watch.overlaps(0x7000_0000, 0x1000));
    assert!(!watch.free(0x4000_3000));
    watch.note(0x4000_3000, 4);
    watch.store(0x4000_5000);
    assert!(watch.free(HIGH + 0x2_0000_3000), "written at one address is written at both");
    assert_eq!(watch.pages(HIGH, 0x40_0000_0000, 9, true), [HIGH + 0x2_0000_3000, HIGH + 0x2_0000_5000]);
    assert!(!watch.free(0x4000_3000));
    watch.unalias(0x4000_0000);
    assert!(watch.free(0x4000_3000));
    watch.alias(0x4000_0000, 0x10000, HIGH);
    watch.forget(HIGH);
    assert!(watch.free(0x4000_3000), "the aliases go with the memory");
}

#[test]
fn an_access_that_faults_is_none() {
    let mut watch = WriteWatch::default();
    assert!(watch.watch(LOW, 0x4000));
    watch.refuse(LOW + 0x1000, 0x1000, true);
    watch.store(LOW + 0x1000);
    watch.load(LOW + 0x1000);
    assert!(!watch.free(LOW + 0x1000));
    watch.refuse(LOW, 0x4000, false);
    watch.store(LOW + 0x1000);
    assert_eq!(all(&mut watch, LOW, 0x4000), [1]);
    watch.refuse(LOW + 0x1000, 0x1000, true);
    assert_eq!(all(&mut watch, LOW, 0x4000), [1], "a new protection leaves what was written");
}
