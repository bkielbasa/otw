//! How often a program's changes tell the desktop (#2272): once for all
//! the changes between two looks of the desktop's, counted here on one
//! program's state (the hook itself is one for all programs).

use super::Published;

#[test]
fn only_the_first_change_since_the_desktop_looked_tells_it() {
    let published = Published::default();
    let shown = published.share();
    // (A new program counts as changed: its first frame.)
    assert!(shown.take_changed());
    let told = (0..1000).filter(|_| shown.note_changed()).count();
    assert_eq!(told, 1, "a thousand changes, one wake");
    // The desktop looked: the next change tells again, once.
    for round in 0..5 {
        assert!(shown.take_changed(), "round {round}");
        assert!(!shown.take_changed(), "round {round}: asked twice");
        assert_eq!((0..100).filter(|_| shown.note_changed()).count(), 1, "round {round}");
    }
}

#[test]
fn every_kind_of_change_counts_as_one() {
    let published = Published::default();
    let shown = published.share();
    let marks: [(&str, fn(&Published)); 3] =
        [("drawn", Published::mark_changed), ("tray", Published::mark_tray_changed), ("layer", Published::mark_layer_changed)];
    for (name, mark) in marks {
        shown.take_changed();
        mark(&published);
        // Told by the mark itself: one more is not the first.
        assert!(!shown.note_changed(), "{name}");
        assert!(shown.take_changed(), "{name}");
    }
}
