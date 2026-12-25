//! TVM_GETNEXTITEM's TVGN_NEXTVISIBLE, TVGN_PREVIOUSVISIBLE and
//! TVGN_LASTVISIBLE as the three-way comparison of #2222 found Windows'
//! (`scripts/windows-oracle/tv2222.c`, run 51830375876, both versions):
//! an item under a collapsed parent has a next and a previous visible
//! item too, the ones it would have were its parents expanded
//! ("grandchild ... next visible child2 previous visible child1" with
//! nothing expanded); a collapsed item's children are passed over
//! ("root ... next visible other"); the last root's last item has none
//! after it. TVGN_LASTVISIBLE is the last item shown ("last visible
//! other").

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

fn siblings(tree: &TreeView, parent: u32) -> &[u32] {
    if parent == 0 {
        &tree.roots
    } else {
        tree.items.get(&parent).map(|p| p.children.as_slice()).unwrap_or(&[])
    }
}

fn expanded_children(tree: &TreeView, handle: u32) -> &[u32] {
    match tree.items.get(&handle) {
        Some(item) if item.state & TVIS_EXPANDED != 0 => &item.children,
        _ => &[],
    }
}

/// The item after `handle` in the list as shown were its parents
/// expanded (0: none).
pub(super) fn next_visible(tree: &TreeView, handle: u32) -> u32 {
    let Some(item) = tree.items.get(&handle) else { return 0 };
    if let Some(&first) = expanded_children(tree, handle).first() {
        return first;
    }
    let (mut at, mut parent) = (handle, item.parent);
    loop {
        let list = siblings(tree, parent);
        if let Some(next) = list.iter().position(|&s| s == at).and_then(|i| list.get(i + 1)) {
            return *next;
        }
        if parent == 0 {
            return 0;
        }
        at = parent;
        parent = tree.items.get(&parent).map_or(0, |p| p.parent);
    }
}

/// The item before `handle` likewise: the previous sibling's last item
/// shown, or the parent (0: none).
pub(super) fn previous_visible(tree: &TreeView, handle: u32) -> u32 {
    let Some(item) = tree.items.get(&handle) else { return 0 };
    let list = siblings(tree, item.parent);
    let Some(index) = list.iter().position(|&s| s == handle) else { return 0 };
    if index == 0 {
        return item.parent;
    }
    let mut last = list[index - 1];
    while let Some(&deeper) = expanded_children(tree, last).last() {
        last = deeper;
    }
    last
}

/// TVGN_LASTVISIBLE: the last item shown.
pub(super) fn last_visible(tree: &TreeView) -> u32 {
    let Some(&root) = tree.roots.last() else { return 0 };
    let mut last = root;
    while let Some(&deeper) = expanded_children(tree, last).last() {
        last = deeper;
    }
    last
}
