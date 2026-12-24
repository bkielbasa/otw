//! The registry alone: which watches a change reaches, the records each
//! keeps, overflow and a folder deleted. Each test watches folders of its
//! own (`/t/<test>`), the registry being the system's.

#[allow(unused_imports)]
use crate as std;
#[allow(unused_imports)]
use crate::prelude::*;

use super::*;

static TOLD: Mutex<Vec<u64>> = Mutex::new(Vec::new());

fn hook(ids: &[u64]) {
    TOLD.lock().unwrap().extend_from_slice(ids);
}

fn told(id: u64) -> bool {
    TOLD.lock().unwrap().contains(&id)
}

fn records(id: u64) -> Vec<(u32, String)> {
    take(id, None).unwrap().records.into_iter().map(|r| (r.action, r.name)).collect()
}

fn r(action: u32, name: &str) -> (u32, String) {
    (action, name.to_string())
}

#[test]
fn each_action_reaches_the_watch_of_its_folder_with_its_name() {
    set_hook(hook);
    let id = watch("/t/actions", false, ALL, Some(4096));
    added("/t/actions/A.txt", false);
    modified("/t/actions/A.txt", SIZE | LAST_WRITE);
    renamed("/t/actions/A.txt", "/t/actions/B.txt", false, false);
    removed("/t/actions/B.txt", false);
    added("/t/actions/Sub", true);
    assert!(told(id));
    assert_eq!(
        records(id),
        [r(ADDED, "A.txt"), r(MODIFIED, "A.txt"), r(RENAMED_OLD_NAME, "A.txt"), r(RENAMED_NEW_NAME, "B.txt"), r(REMOVED, "B.txt"), r(ADDED, "Sub")]
    );
    assert_eq!(records(id), [], "taken, it starts again");
    unwatch(id);
}

#[test]
fn the_filter_takes_only_the_changes_it_names() {
    let files = watch("/t/filter", false, FILE_NAME, Some(4096));
    let dirs = watch("/t/filter", false, DIR_NAME, Some(4096));
    let attrs = watch("/t/filter", false, ATTRIBUTES, Some(4096));
    let writes = watch("/t/filter", false, LAST_WRITE, Some(4096));
    added("/t/filter/f", false);
    added("/t/filter/d", true);
    modified("/t/filter/f", ATTRIBUTES);
    modified("/t/filter/f", SIZE | LAST_WRITE);
    modified("/t/filter/f", CREATION);
    assert_eq!(records(files), [r(ADDED, "f")]);
    assert_eq!(records(dirs), [r(ADDED, "d")]);
    assert_eq!(records(attrs), [r(MODIFIED, "f")]);
    assert_eq!(records(writes), [r(MODIFIED, "f")]);
    for id in [files, dirs, attrs, writes] {
        unwatch(id);
    }
}

#[test]
fn a_subtree_counts_only_when_asked_for_and_names_are_relative() {
    let flat = watch("/t/tree", false, ALL, Some(4096));
    let deep = watch("/T/Tree/", true, ALL, Some(4096));
    let other = watch("/t/tree2", true, ALL, Some(4096));
    added("/t/tree/sub/x.txt", false);
    added("\\t\\tree\\sub\\deeper\\Y.txt", false);
    assert_eq!(records(flat), []);
    // (Each folder a name was made in, as last written, first: `dir1831.c
    // c-sub-tree`.)
    assert_eq!(records(deep), [r(MODIFIED, "sub"), r(ADDED, "sub\\x.txt"), r(MODIFIED, "sub\\deeper"), r(ADDED, "sub\\deeper\\Y.txt")]);
    assert_eq!(records(other), [], "a folder whose name starts the same is another");
    assert!(!ready(flat));
    for id in [flat, deep, other] {
        unwatch(id);
    }
}

#[test]
fn a_move_between_folders_is_removed_there_and_added_here() {
    let a = watch("/t/move/a", false, FILE_NAME, Some(4096));
    let b = watch("/t/move/b", false, FILE_NAME, Some(4096));
    let both = watch("/t/move", true, FILE_NAME, Some(4096));
    renamed("/t/move/a/f", "/t/move/b/g", false, false);
    assert_eq!(records(a), [r(REMOVED, "f")]);
    assert_eq!(records(b), [r(ADDED, "g")]);
    assert_eq!(records(both), [r(REMOVED, "a\\f"), r(ADDED, "b\\g")]);
    // Over a file of that name: it is removed first (`c-rename-replace`).
    renamed("/t/move/a/x", "/t/move/a/y", false, true);
    assert_eq!(records(a), [r(REMOVED, "y"), r(RENAMED_OLD_NAME, "x"), r(RENAMED_NEW_NAME, "y")]);
    for id in [a, b, both] {
        unwatch(id);
    }
}

#[test]
fn more_than_the_buffer_holds_is_an_overflow_and_the_records_go() {
    // 12 + 2 * 3 = 18, 20 a record: two fit in 40.
    let id = watch("/t/over", false, FILE_NAME, Some(40));
    added("/t/over/abc", false);
    added("/t/over/def", false);
    let taken = take(id, None).unwrap();
    assert_eq!((taken.records.len(), taken.overflow), (2, false));
    added("/t/over/abc", false);
    added("/t/over/def", false);
    added("/t/over/ghi", false);
    let taken = take(id, None).unwrap();
    assert!(taken.overflow && taken.records.is_empty() && taken.changed);
    added("/t/over/abc", false);
    added("/t/over/def", false);
    let taken = take(id, Some(20)).unwrap();
    assert!(taken.overflow && taken.records.is_empty(), "the call's own buffer is smaller");
    unwatch(id);
}

#[test]
fn a_watch_without_records_is_only_marked_changed() {
    let id = watch("/t/marked", false, FILE_NAME, None);
    assert!(!ready(id));
    added("/t/marked/a", false);
    added("/t/marked/b", false);
    assert!(ready(id));
    let taken = take(id, None).unwrap();
    assert!(taken.changed && taken.records.is_empty() && !taken.overflow);
    assert!(!ready(id));
    unwatch(id);
}

#[test]
fn the_folder_deleted_marks_its_watches_and_those_below_gone() {
    let id = watch("/t/gone/x", false, ALL, Some(4096));
    let below = watch("/t/gone/x/y", false, ALL, Some(4096));
    let parent = watch("/t/gone", false, ALL, Some(4096));
    removed("/t/gone/x", true);
    assert!(ready(id) && ready(below));
    assert!(take(id, None).unwrap().gone);
    assert!(take(below, None).unwrap().gone);
    let taken = take(parent, None).unwrap();
    assert!(!taken.gone);
    assert_eq!(taken.records, [Record { action: REMOVED, name: "x".into() }]);
    for id in [id, below, parent] {
        unwatch(id);
    }
}

#[test]
fn record_sizes_are_dword_aligned() {
    assert_eq!(Record { action: 1, name: "a".into() }.size(), 16);
    assert_eq!(Record { action: 1, name: "ab".into() }.size(), 16);
    assert_eq!(Record { action: 1, name: "abc".into() }.size(), 20);
    assert_eq!(key("C:\\Users\\Me\\"), "c:/users/me");
    assert_eq!(key("C:\\"), "c:/");
}
