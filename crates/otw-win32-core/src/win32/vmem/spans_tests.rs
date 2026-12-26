//! The set of address ranges (`Spans`): ranges join and split, and it
//! answers what of a range is in it.

use super::spans::Spans;

fn list(spans: &Spans) -> Vec<(u64, u64)> {
    spans.iter().collect()
}

#[test]
fn ranges_added_join_where_they_touch_or_overlap() {
    let mut spans = Spans::default();
    assert!(spans.is_empty());
    spans.add(0x3000, 0x5000);
    spans.add(0x8000, 0x9000);
    assert_eq!(list(&spans), [(0x3000, 0x5000), (0x8000, 0x9000)]);
    // Touching at an end, overlapping, inside, and over several.
    spans.add(0x5000, 0x6000);
    assert_eq!(list(&spans), [(0x3000, 0x6000), (0x8000, 0x9000)]);
    spans.add(0x2000, 0x3800);
    assert_eq!(list(&spans), [(0x2000, 0x6000), (0x8000, 0x9000)]);
    spans.add(0x4000, 0x5000);
    assert_eq!(list(&spans), [(0x2000, 0x6000), (0x8000, 0x9000)]);
    spans.add(0x1000, 0xA000);
    assert_eq!(list(&spans), [(0x1000, 0xA000)]);
    // A range of no bytes is nothing.
    spans.add(0xC000, 0xC000);
    spans.add(0xD000, 0xC000);
    assert_eq!(list(&spans), [(0x1000, 0xA000)]);
}

#[test]
fn a_range_removed_splits_and_trims_what_it_meets() {
    let mut spans = Spans::default();
    spans.add(0x1000, 0xA000);
    spans.remove(0x3000, 0x4000);
    assert_eq!(list(&spans), [(0x1000, 0x3000), (0x4000, 0xA000)]);
    spans.remove(0x2000, 0x5000);
    assert_eq!(list(&spans), [(0x1000, 0x2000), (0x5000, 0xA000)]);
    spans.remove(0x9000, 0x10000);
    assert_eq!(list(&spans), [(0x1000, 0x2000), (0x5000, 0x9000)]);
    // Nothing there, and a range of no bytes.
    spans.remove(0x2000, 0x5000);
    spans.remove(0x6000, 0x6000);
    assert_eq!(list(&spans), [(0x1000, 0x2000), (0x5000, 0x9000)]);
    spans.remove(0, u64::MAX);
    assert!(spans.is_empty());
}

#[test]
fn it_tells_what_of_a_range_is_in_it() {
    let mut spans = Spans::default();
    spans.add(0x2000, 0x4000);
    spans.add(0x6000, 0x7000);
    assert_eq!(spans.at(0x2000), Some((0x2000, 0x4000)));
    assert_eq!(spans.at(0x3FFF), Some((0x2000, 0x4000)));
    assert_eq!(spans.at(0x4000), None);
    assert_eq!(spans.at(0x1FFF), None);
    assert_eq!(spans.within(0x1000, 0x8000), [(0x2000, 0x4000), (0x6000, 0x7000)]);
    assert_eq!(spans.within(0x3000, 0x6800), [(0x3000, 0x4000), (0x6000, 0x6800)]);
    assert!(spans.within(0x4000, 0x6000).is_empty());
    assert_eq!(spans.outside(0x1000, 0x8000), [(0x1000, 0x2000), (0x4000, 0x6000), (0x7000, 0x8000)]);
    assert!(spans.outside(0x2000, 0x4000).is_empty());
    assert_eq!(spans.outside(0x3000, 0x6800), [(0x4000, 0x6000)]);
    assert_eq!(spans.outside(0x8000, 0x9000), [(0x8000, 0x9000)]);
    assert!(spans.covers(0x2000, 0x4000));
    assert!(spans.covers(0x3000, 0x3800));
    assert!(!spans.covers(0x2000, 0x4001));
    assert!(!spans.covers(0x2000, 0x7000), "a hole between");
    assert!(!spans.covers(0x3000, 0x3000), "no bytes");
}
