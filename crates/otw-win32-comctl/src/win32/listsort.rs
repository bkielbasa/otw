//! How a list view orders its items (#712).
//!
//! A list view with LVS_SORTASCENDING or LVS_SORTDESCENDING puts an item
//! whose label it is given before the first item whose label sorts at or
//! after it (descending: at or before), comparing them as lstrcmpW does
//! (Windows' linguistic order, `collate::nls`): the scan Wine's
//! LISTVIEW_InsertItemT makes, which its tests show Windows makes too (an
//! item goes in among unsorted items before the first one not below it).
//!
//! LVM_SORTITEMS and LVM_SORTITEMSEX order the items by the program's own
//! comparison function. That is guest code, and it may answer anything:
//! the sort here is a stable bottom-up merge sort, which asks at most
//! n * ceil(log2 n) questions and ends with every item placed once,
//! whatever the answers are (Rust's own sorts may panic on an order that
//! is not total). If a call fails, the sort stops and the order is kept.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::cmp::Ordering;

use crate::win32::collate::nls;

/// textcmpWT of Wine's list view: how an item's label (None: the parent
/// gives it, LPSTR_TEXTCALLBACK) compares with a new one, -1, 0 or 1;
/// labels are UTF-16, as the list keeps them (#717). A label the parent
/// gives sorts before every other.
pub fn label_cmp(item: Option<&[u16]>, new: &[u16]) -> i32 {
    match item {
        None => -1,
        Some(item) => match nls::compare(item, new, 0) {
            Ordering::Less => -1,
            Ordering::Equal => 0,
            Ordering::Greater => 1,
        },
    }
}

/// Where a sorted list puts an item labelled `new` among items with
/// `labels` (in their order): before the first whose label compares at
/// or after it (`descending`: at or before it), else last.
pub fn sorted_place<'a>(labels: impl IntoIterator<Item = Option<&'a [u16]>>, new: &[u16], descending: bool) -> usize {
    let mut place = 0;
    for label in labels {
        let order = label_cmp(label, new);
        if (if descending { -order } else { order }) >= 0 {
            break;
        }
        place += 1;
    }
    place
}

/// Sort `order` stably by `compare`, which answers below 0 when its first
/// item goes first, above 0 when its second does (a program's
/// PFNLVCOMPARE). A bottom-up merge sort: at most n * ceil(log2 n) calls,
/// each item ending in one place, whatever `compare` answers. When it
/// fails (Err), `order` is left as it was and the error is given back.
pub fn merge_sort<E>(order: &mut Vec<usize>, mut compare: impl FnMut(usize, usize) -> Result<i32, E>) -> Result<(), E> {
    let n = order.len();
    let mut from = order.clone();
    let mut to = vec![0usize; n];
    let mut width = 1;
    while width < n {
        let mut lo = 0;
        while lo < n {
            let mid = (lo + width).min(n);
            let hi = (lo + 2 * width).min(n);
            let (mut i, mut j, mut k) = (lo, mid, lo);
            while i < mid && j < hi {
                // The right one first only when the left one sorts after
                // it: equal items keep their order.
                if compare(from[i], from[j])? > 0 {
                    to[k] = from[j];
                    j += 1;
                } else {
                    to[k] = from[i];
                    i += 1;
                }
                k += 1;
            }
            to[k..k + (mid - i)].copy_from_slice(&from[i..mid]);
            k += mid - i;
            to[k..k + (hi - j)].copy_from_slice(&from[j..hi]);
            lo = hi;
        }
        core::mem::swap(&mut from, &mut to);
        width *= 2;
    }
    *order = from;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// #712: labels compare as lstrcmpW: "a" before "B" (case only where
    /// nothing else differs, lower first), digits before letters; a
    /// label the parent gives before all.
    #[test]
    fn labels_compare_as_lstrcmpw() {
        let cmp = |item: Option<&str>, new: &str| label_cmp(item.map(w).as_deref(), &w(new));
        assert_eq!(cmp(Some("a"), "B"), -1);
        assert_eq!(cmp(Some("B"), "a"), 1);
        assert_eq!(cmp(Some("a"), "A"), -1);
        assert_eq!(cmp(Some("0"), "A"), -1);
        assert_eq!(cmp(Some("same"), "same"), 0);
        assert_eq!(cmp(Some("co-op"), "coop"), 1, "a hyphen weighs least, after the letters");
        assert_eq!(cmp(None, ""), -1);
    }

    /// UTF-16 of `text`.
    fn w(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    /// `new`'s place among `labels` (None: the parent gives it).
    fn place(labels: &[Option<&str>], new: &str, descending: bool) -> usize {
        let labels: Vec<Option<Vec<u16>>> = labels.iter().map(|l| l.map(w)).collect();
        sorted_place(labels.iter().map(|l| l.as_deref()), &w(new), descending)
    }

    /// #712, Wine's test_sorting (passes on Windows): items "B", "C", "A"
    /// put in before LVS_SORTASCENDING was set keep their order; "D" goes
    /// last (every label is below it), "0" first (before "B", the first
    /// not below it).
    #[test]
    fn a_new_label_goes_before_the_first_not_below_it() {
        let labels = [Some("B"), Some("C"), Some("A")];
        assert_eq!(place(&labels, "D", false), 3);
        assert_eq!(place(&labels, "0", false), 0);
        // Sorted: among equals the new one goes first.
        let sorted = [Some("apple"), Some("Banana"), Some("cherry"), Some("cherry")];
        assert_eq!(place(&sorted, "banana", false), 1, "\"banana\" before \"Banana\"");
        assert_eq!(place(&sorted, "cherry", false), 2);
        assert_eq!(place(&sorted, "zebra", false), 4);
        // Descending: before the first at or below it.
        let down = [Some("pear"), Some("fig"), Some("apple")];
        assert_eq!(place(&down, "kiwi", true), 1);
        assert_eq!(place(&down, "fig", true), 1);
        assert_eq!(place(&down, "zz", true), 0);
        // A label the parent gives: passed going up, stopped at going down.
        assert_eq!(place(&[None, Some("m")], "a", false), 1);
        assert_eq!(place(&[None, Some("m")], "a", true), 0);
        assert_eq!(place(&[], "a", false), 0);
    }

    /// #712: the sort is stable and orders by the answers.
    #[test]
    fn the_merge_sort_is_stable() {
        let keys = [3, 1, 2, 1, 3, 0, 2];
        let mut order: Vec<usize> = (0..keys.len()).collect();
        merge_sort::<()>(&mut order, |a, b| Ok(keys[a] - keys[b])).unwrap();
        assert_eq!(order, vec![5, 1, 3, 2, 6, 0, 4]);
        let mut order: Vec<usize> = (0..keys.len()).collect();
        merge_sort::<()>(&mut order, |a, b| Ok(keys[b] - keys[a])).unwrap();
        assert_eq!(order, vec![0, 4, 2, 6, 1, 3, 5], "descending, equals in their order");
        for n in [0, 1, 2] {
            let mut order: Vec<usize> = (0..n).collect();
            merge_sort::<()>(&mut order, |_, _| Ok(1)).unwrap();
            assert_eq!(order.len(), n);
        }
    }

    /// #712: a callback that answers anything (always "after", random,
    /// contradicting itself) ends the sort in a bounded number of calls
    /// with every item once; a failing call keeps the order.
    #[test]
    fn an_inconsistent_callback_cannot_break_the_sort() {
        for n in [2usize, 3, 7, 64, 1000] {
            let bound = n * (usize::BITS - (n - 1).leading_zeros()) as usize;
            let mut seed = 0x1234_5678u32;
            let answers: [&dyn Fn(&mut u32, usize, usize) -> i32; 4] = [
                &|_, _, _| 1,
                &|_, _, _| -1,
                &|s, _, _| {
                    *s = s.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    (*s >> 16) as i32 % 3 - 1
                },
                &|_, a, b| if (a + b) % 2 == 0 { 1 } else { -1 },
            ];
            for answer in answers {
                let mut calls = 0;
                let mut order: Vec<usize> = (0..n).collect();
                merge_sort::<()>(&mut order, |a, b| {
                    calls += 1;
                    Ok(answer(&mut seed, a, b))
                })
                .unwrap();
                assert!(calls <= bound, "{n}: {calls} calls");
                let mut seen = order.clone();
                seen.sort();
                assert_eq!(seen, (0..n).collect::<Vec<_>>(), "{n}: each item once");
            }
        }
        let mut order = vec![2, 0, 1];
        let mut calls = 0;
        assert_eq!(merge_sort(&mut order, |_, _| {
            calls += 1;
            if calls == 2 { Err("gone") } else { Ok(1) }
        }), Err("gone"));
        assert_eq!(order, vec![2, 0, 1], "kept");
    }
}
