//! An import's argument count is asked once (#2860): counted asks, no
//! clock.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use core::cell::Cell;

/// `calls` calls of the import at `index`, each answered `answer`: the
/// counts the callers got, and how often the subsystem was asked.
fn called(counts: &ArgCounts, index: usize, calls: usize, answer: Option<usize>) -> (Vec<Option<usize>>, usize) {
    let asked = Cell::new(0);
    let got = (0..calls)
        .map(|_| {
            counts.of(index, 4, || {
                asked.set(asked.get() + 1);
                answer
            })
        })
        .collect();
    (got, asked.get())
}

#[test]
fn a_count_is_asked_once_however_often_the_import_is_called() {
    let counts = ArgCounts::new();
    assert_eq!(called(&counts, 2, 1000, Some(3)), (vec![Some(3); 1000], 1));
    // Kept: whatever would be said now.
    assert_eq!(called(&counts, 2, 5, Some(7)), (vec![Some(3); 5], 0));
    assert_eq!(called(&counts, 2, 5, None), (vec![Some(3); 5], 0));
}

#[test]
fn each_import_has_its_own_count_and_none_is_a_count_too() {
    let counts = ArgCounts::new();
    assert_eq!(called(&counts, 0, 3, Some(0)), (vec![Some(0); 3], 1), "a function of no arguments");
    assert_eq!(called(&counts, 1, 3, Some(12)), (vec![Some(12); 3], 1));
    assert_eq!(called(&counts, 3, 3, Some(1)), (vec![Some(1); 3], 1));
    assert_eq!(called(&counts, 0, 1, Some(9)), (vec![Some(0)], 0));
    assert_eq!(called(&counts, 1, 1, Some(9)), (vec![Some(12)], 0));
}

#[test]
fn a_function_not_known_is_asked_again_until_it_is() {
    let counts = ArgCounts::new();
    // (A function OTW lacks; a thunk GetProcAddress has not handed out.)
    assert_eq!(called(&counts, 1, 4, None), (vec![None; 4], 4));
    // Handed out since: known from now on.
    assert_eq!(called(&counts, 1, 4, Some(2)), (vec![Some(2); 4], 1));
}

#[test]
fn an_index_past_the_imports_and_a_count_too_big_to_keep_are_asked_every_time() {
    let counts = ArgCounts::new();
    assert_eq!(called(&counts, 4, 3, Some(5)), (vec![Some(5); 3], 3));
    assert_eq!(called(&counts, 400, 3, Some(5)), (vec![Some(5); 3], 3));
    assert_eq!(called(&counts, 0, 3, Some(usize::from(u16::MAX))), (vec![Some(65_535); 3], 3));
    assert_eq!(called(&counts, 0, 3, Some(1 << 40)), (vec![Some(1 << 40); 3], 3));
    assert_eq!(called(&counts, 0, 3, Some(65_534)), (vec![Some(65_534); 3], 1), "the most that is kept");
}

#[test]
fn threads_read_the_same_counts() {
    let counts = std::sync::Arc::new(ArgCounts::new());
    assert_eq!(counts.of(1, 2, || Some(6)), Some(6));
    let other = counts.clone();
    let seen = ::std::thread::spawn(move || other.of(1, 2, || None)).join().unwrap();
    assert_eq!(seen, Some(6));
}
