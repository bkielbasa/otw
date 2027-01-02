//! A tree's items: setting and reading them, what the parent is asked and told, selecting, expanding, deleting and sorting.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Apply a TVITEM's fields (mask at 0, state 8, state mask 12, text 16,
/// image 24, selected image 28, children 32, lParam 36) to an item.
pub(super) fn apply_item(memory: &mut dyn GuestMemory, item: &mut TreeItem, va: u64, wide: bool) {
    // TVITEM in the process's layout: mask, hItem, state, stateMask,
    // pszText, cchTextMax, iImage, iSelectedImage, cChildren, lParam;
    // it and its text whole (a 64-bit program's may be above 4 GiB,
    // #2076).
    let v = View::new_at(memory, &TVITEM, va);
    let mask = v.get32(memory, 0);
    // A callback (LPSTR_TEXTCALLBACK, I_IMAGECALLBACK,
    // I_CHILDRENCALLBACK) is asked of the parent when needed; anything
    // else ends one (#733).
    if mask & TVIF_TEXT != 0 {
        let text = v.get(memory, 4);
        let callback = text as u32 == LPSTR_TEXTCALLBACK;
        // A NULL pszText is a callback too (Wine's tests: on Windows).
        item.set_callback(TVIF_TEXT, text == 0 || callback);
        item.text = if text >= 0x10000 && !callback { text_of(memory, text, wide) } else { Vec::new() };
    }
    if mask & TVIF_IMAGE != 0 {
        item.image = v.get32(memory, 6) as i32;
        item.set_callback(TVIF_IMAGE, item.image == I_CALLBACK);
    }
    if mask & TVIF_SELECTEDIMAGE != 0 {
        item.selected_image = v.get32(memory, 7) as i32;
        item.set_callback(TVIF_SELECTEDIMAGE, item.selected_image == I_CALLBACK);
    }
    if mask & TVIF_STATE != 0 {
        let state_mask = v.get32(memory, 3);
        item.state = (item.state & !state_mask) | (v.get32(memory, 2) & state_mask);
    }
    if mask & TVIF_CHILDREN != 0 {
        let children = v.get32(memory, 8) as i32;
        item.set_callback(TVIF_CHILDREN, children == I_CALLBACK);
        item.has_children = children != 0 && children != I_CALLBACK;
    }
    if mask & TVIF_PARAM != 0 {
        item.lparam = v.get(memory, 9);
    }
}

/// Ask the parent for what an item leaves to it (TVN_GETDISPINFO, #733),
/// as Wine's TREEVIEW_UpdateDispInfo: those of `mask` (TVIF_*) that are
/// callbacks, in an NMTVDISPINFO with the item's handle, state and
/// lParam and a buffer of 260 characters for the text. The answer is
/// kept: the text (in the buffer or where pszText points, read as UTF-16
/// if the parent changed the code to TVN_GETDISPINFOW), the images,
/// cChildren, a state it gives (TVIF_STATE with its stateMask); with
/// TVIF_DI_SETITEM they stop being callbacks.
pub(super) fn dispinfo(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, handle: u32, mask: u32) {
    let Some(item) = with_tree(ctx, hwnd, |tree| tree.items.get(&handle).cloned()) else { return };
    let mask = mask & item.callback;
    if mask == 0 {
        return;
    }
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) if window.parent != 0 => (window.parent, window.id),
        _ => return,
    };
    let wide = crate::win32::controls::sends_wide(ctx, hwnd);
    const CAPACITY: u32 = 260;
    let header = NMHDR.size(memory.ptr_size() == 8);
    let size = header + TVITEM.size(memory.ptr_size() == 8);
    let block = ctx.shared.borrow_mut().heap.alloc(size + 2 * CAPACITY).unwrap_or(0);
    if block == 0 {
        return;
    }
    let _ = memory.write_bytes(block, &vec![0; (size + 2 * CAPACITY) as usize]);
    let nmhdr = View::new(memory, &NMHDR, block);
    for (index, value) in [hwnd, id, notify_code(TVN_GETDISPINFOA, wide)].into_iter().enumerate() {
        nmhdr.set(memory, index, value);
    }
    let tv = View::new(memory, &TVITEM, block + header);
    let children = if item.callback & TVIF_CHILDREN != 0 { I_CALLBACK as u32 } else { u32::from(item.has_children || !item.children.is_empty()) };
    for (index, value) in [(0, mask), (1, handle), (2, item.state), (4, block + size), (5, CAPACITY), (6, item.image as u32), (7, item.selected_image as u32), (8, children)] {
        tv.set(memory, index, value);
    }
    tv.set_wide(memory, 9, item.lparam);
    user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    let answer = tv.get32(memory, 0);
    // (Whole: a 64-bit parent may point it at its own text above 4 GiB,
    // #2076.)
    let text_va = tv.get(memory, 4);
    let wide_answer = wide || nmhdr.get32(memory, 2) == TVN_GETDISPINFOW;
    let text = if text_va >= 0x10000 && text_va as u32 != LPSTR_TEXTCALLBACK { text_of(memory, text_va, wide_answer) } else { Vec::new() };
    let (state, state_mask) = (tv.get32(memory, 2), tv.get32(memory, 3));
    let (image, selected_image, children) = (tv.get32(memory, 6) as i32, tv.get32(memory, 7) as i32, tv.get32(memory, 8) as i32);
    ctx.shared.borrow_mut().heap.free(block);
    with_tree(ctx, hwnd, |tree| {
        let Some(item) = tree.items.get_mut(&handle) else { return };
        // TVM_SETITEM from the parent meanwhile may have ended some.
        let mask = mask & item.callback;
        if mask & TVIF_TEXT != 0 {
            item.text = text;
        }
        if mask & TVIF_IMAGE != 0 {
            item.image = image;
        }
        if mask & TVIF_SELECTEDIMAGE != 0 {
            item.selected_image = selected_image;
        }
        if mask & TVIF_CHILDREN != 0 {
            item.has_children = children != 0 && children != I_CALLBACK;
        }
        if answer & TVIF_STATE != 0 {
            item.state = (item.state & !state_mask) | (state & state_mask);
        }
        if answer & TVIF_DI_SETITEM != 0 {
            item.callback &= !answer;
        }
    });
}

/// Fill a TVITEM from an item, as its mask asks.
pub(super) fn write_item(memory: &mut dyn GuestMemory, handle: u32, item: &TreeItem, va: u64, wide: bool) {
    // (The TVITEM and its buffer whole, #2076.)
    let v = View::new_at(memory, &TVITEM, va);
    let mask = v.get32(memory, 0);
    v.set(memory, 1, handle);
    if mask & TVIF_STATE != 0 {
        let state_mask = v.get32(memory, 3);
        v.set(memory, 2, item.state & state_mask);
    }
    if mask & TVIF_TEXT != 0 {
        let buffer = v.get(memory, 4);
        let capacity = v.get32(memory, 5) as usize;
        if buffer != 0 && capacity > 0 {
            // UTF-16 for W, the code page's for A, cut to the buffer.
            if wide {
                let count = item.text.len().min(capacity - 1);
                unicode::write_wide_at(memory, buffer, &item.text[..count], true);
            } else {
                let mut bytes = unicode::wide_to_ansi(&item.text);
                bytes.truncate(capacity - 1);
                bytes.push(0);
                let _ = memory.write_bytes_at(buffer, &bytes);
            }
        }
    }
    if mask & TVIF_IMAGE != 0 {
        v.set(memory, 6, item.image as u32);
    }
    if mask & TVIF_SELECTEDIMAGE != 0 {
        v.set(memory, 7, item.selected_image as u32);
    }
    if mask & TVIF_CHILDREN != 0 {
        v.set(memory, 8, u32::from(item.with_children()));
    }
    if mask & TVIF_PARAM != 0 {
        v.set_wide(memory, 9, item.lparam);
    }
}

/// Offsets in an NMTREEVIEW: (action, itemOld, itemNew), after the NMHDR.
pub(super) fn nmtreeview_offsets(memory: &dyn GuestMemory) -> (u32, u32, u32, u32) {
    let x64 = memory.ptr_size() == 8;
    let header = NMHDR.size(x64);
    let align = if x64 { 8 } else { 4 };
    let old = (header + 4 + align - 1) & !(align - 1);
    let new = old + TVITEM.size(x64);
    (header, old, new, new + TVITEM.size(x64) + 8)
}

/// Send WM_NOTIFY with an NMTREEVIEW (header, action, old item, new item,
/// point) or a plain NMHDR.
pub(super) fn notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, action: u32, old: u32, new: u32) -> u32 {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) => (window.parent, window.id),
        None => return 0,
    };
    if parent == 0 {
        return 0;
    }
    let code = notify_code(code, crate::win32::controls::sends_wide(ctx, hwnd));
    // NMTREEVIEW in the process's layout.
    let (action_at, old_at, new_at, size) = nmtreeview_offsets(memory);
    let block = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
    let _ = memory.write_bytes(block, &vec![0; size as usize]);
    let header = View::new(memory, &NMHDR, block);
    for (index, value) in [hwnd, id, code].into_iter().enumerate() {
        header.set(memory, index, value);
    }
    let _ = memory.write_u32(block + action_at, action);
    // What Windows fills of the two items (#2235; tv2222, run
    // 51849997690): TVN_SELCHANGING and TVN_SELCHANGED the handle, state
    // and lParam of both, the mask there even for no item ("old 0 mask 1c
    // state 0 new b mask 1c state 0 lparam 301"); TVN_ITEMEXPANDING and
    // TVN_ITEMEXPANDED the new item's images too ("new root mask 3e"),
    // and its cChildren when it was given one ("new other mask 7e").
    let selection = matches!(notify_code(code, false), TVN_SELCHANGINGA | TVN_SELCHANGEDA);
    for (offset, handle) in [(old_at, old), (new_at, new)] {
        if handle == 0 {
            if selection {
                let _ = memory.write_u32(block + offset, TVIF_SELECTION);
            }
            continue;
        }
        let item = with_tree(ctx, hwnd, |tree| tree.items.get(&handle).cloned());
        if let Some(item) = item {
            let mask = if selection {
                TVIF_SELECTION
            } else if item.has_children {
                TVIF_HANDLE_ALL | TVIF_CHILDREN
            } else {
                TVIF_HANDLE_ALL
            };
            let _ = memory.write_u32(block + offset, mask);
            // The whole state, as Windows gives it (tree984: itemNew's
            // 1000 at TVN_SELCHANGING, 1002 at TVN_SELCHANGED, #984).
            View::new(memory, &TVITEM, block + offset).set(memory, 3, 0xFFFF);
            write_item(memory, handle, &item, u64::from(block + offset), false);
        }
    }
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    ctx.shared.borrow_mut().heap.free(block);
    result
}

/// The code a TVN_* notification has for a parent that takes Unicode
/// (`wide`, as WM_NOTIFYFORMAT answers): the W twin of an A code that
/// has one (TVN_SELCHANGINGA -401 to TVN_ENDLABELEDITA -411: W is 49
/// lower; a .NET 8 TreeView hears only those, #735); others are the
/// same.
pub(super) fn notify_code(code: u32, wide: bool) -> u32 {
    let signed = code as i32;
    if wide && (-411..=-401).contains(&signed) {
        (signed - 49) as u32
    } else {
        code
    }
}

/// The fields filled in NMTREEVIEW items.
const TVIF_HANDLE_ALL: u32 = TVIF_STATE | TVIF_PARAM | TVIF_IMAGE | TVIF_SELECTEDIMAGE | 0x10;
/// Those of TVN_SELCHANGING and TVN_SELCHANGED: TVIF_HANDLE, TVIF_STATE
/// and TVIF_PARAM.
const TVIF_SELECTION: u32 = TVIF_STATE | TVIF_PARAM | 0x10;
/// TVN_DELETEITEMA, and its item's TVIF_HANDLE | TVIF_PARAM.
const TVN_DELETEITEMA: u32 = (-409i32) as u32;
const TVIF_DELETED: u32 = TVIF_PARAM | 0x10;

/// The items under `handle` and itself, in the order Windows tells them
/// deleted: an item's children before it (tv2222: TVM_DELETEITEM of
/// child1 tells "grandchild" then "child1").
pub(super) fn going(tree: &TreeView, handle: u32, into: &mut Vec<(u32, u64)>) {
    let Some(item) = tree.items.get(&handle) else { return };
    for &child in &item.children {
        going(tree, child, into);
    }
    into.push((handle, item.lparam));
}

/// TVN_DELETEITEM for each of `items` (handle and lParam), which are
/// about to go: an NMTREEVIEW whose itemOld has the handle and the
/// lParam, mask TVIF_HANDLE | TVIF_PARAM ("notify tree TVN_DELETEITEMA
/// old grandchild mask 14 lparam 303"); #2235.
pub(super) fn tell_deleted(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, items: &[(u32, u64)]) {
    let Some((parent, id)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.parent, w.id)).filter(|w| w.0 != 0) else { return };
    let code = notify_code(TVN_DELETEITEMA, crate::win32::controls::sends_wide(ctx, hwnd));
    let (_, old_at, _, size) = nmtreeview_offsets(memory);
    for &(handle, lparam) in items {
        if ctx.shared.borrow().gui.window(parent).is_none() {
            return;
        }
        let block = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
        let _ = memory.write_bytes(block, &vec![0; size as usize]);
        let header = View::new(memory, &NMHDR, block);
        for (index, value) in [hwnd, id, code].into_iter().enumerate() {
            header.set(memory, index, value);
        }
        let item = View::new(memory, &TVITEM, block + old_at);
        item.set(memory, 0, TVIF_DELETED);
        item.set(memory, 1, handle);
        item.set_wide(memory, 9, lparam);
        user::send(ctx, memory, parent, WM_NOTIFY, id, block);
        ctx.shared.borrow_mut().heap.free(block);
    }
}

/// The item that takes the selection when `handle`, selected or above
/// the selected item, is deleted (0: none): the next one beside it;
/// without one, version 5 its parent and then the one before it,
/// version 6 the one before it and then its parent.
///
/// Windows Server 2025 and 2022, x86 and x64 (#2354;
/// `scripts/windows-oracle/tv2354.c`, "successor", run 51932768481: top
/// items A (a1, a2, a3), B (b1) and C): "a1 selected, a1 deleted ...
/// selection a2"; a3 deleted "selection A" in version 5 and "selection
/// a2" in version 6; b1 deleted B; A deleted, also with a2 selected, B;
/// C deleted B; an item beside or below the selection deleted leaves it;
/// the only item "selection 0".
pub(super) fn successor(tree: &TreeView, handle: u32) -> u32 {
    let Some(item) = tree.items.get(&handle) else { return 0 };
    let list = if item.parent == 0 { &tree.roots } else { tree.items.get(&item.parent).map_or(&tree.roots, |p| &p.children) };
    let Some(at) = list.iter().position(|&s| s == handle) else { return 0 };
    let next = list.get(at + 1).copied();
    let before = at.checked_sub(1).map(|i| list[i]);
    let parent = Some(item.parent).filter(|&p| p != 0);
    if tree.v6 { next.or(before).or(parent) } else { next.or(parent).or(before) }.unwrap_or(0)
}

/// An item about to be deleted is no longer expanded, of which nobody is
/// told (tv2354, version 6: the states a deleted item with children is
/// told with are "new 42 old 40" where it was 60, expanded; one without
/// children keeps it, "B new 60 old 62"). When every item goes (TVI_ROOT,
/// the window destroyed) the top items are so before the first one
/// goes: "A new 40 old 42", then "B new 42 old 40".
pub(super) fn folded(tree: &mut TreeView, handle: u32) {
    if let Some(item) = tree.items.get_mut(&handle).filter(|item| !item.children.is_empty()) {
        item.state &= !TVIS_EXPANDED;
    }
}

/// Delete every item (TVM_DELETEITEM of TVI_ROOT, WM_DESTROY, `quiet`):
/// the top items one after the other (`delete_told`).
pub(super) fn delete_all(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, quiet: bool) {
    let roots = with_tree(ctx, hwnd, |tree| {
        let roots = tree.roots.clone();
        for &root in &roots {
            folded(tree, root);
        }
        roots
    });
    for root in roots {
        delete_told(ctx, memory, hwnd, root, quiet);
    }
}

/// Delete `handle` and the items under it as TVM_DELETEITEM does, the
/// parent told and the selection moved on (`quiet`: without
/// TVN_SELCHANGING and TVN_SELCHANGED, as the window is destroyed).
///
/// Windows (tv2354, "destroyed" and "successor", runs 51931677757 and
/// 51932768481): TVN_DELETEITEM for each item, an item's children
/// before it; then, the selection having been on one of them,
/// TVN_SELCHANGING and TVN_SELCHANGED "action 0 old 0 ... new" the
/// successor. Version 6 tells of the states round it (TVN_ITEMCHANGING
/// and TVN_ITEMCHANGED): the selected item below the deleted one "new 0
/// old 2" and the deleted one "new 42 old 40" before the
/// TVN_DELETEITEMs, the deleted one "new 40 old 42" after them. TVI_ROOT
/// deletes the top items one after the other like this ("TVI_ROOT
/// deleted": "DEL ... root", then TVN_SELCHANGING to "last", then its
/// TVN_DELETEITEM), and so does a tree being destroyed, which tells of
/// the states but of no selection.
pub(super) fn delete_told(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, handle: u32, quiet: bool) {
    let style = style(ctx, hwnd);
    let (gone, selected, next) = with_tree(ctx, hwnd, |tree| {
        folded(tree, handle);
        let mut gone = Vec::new();
        going(tree, handle, &mut gone);
        let selected = Some(tree.selected).filter(|s| *s != 0 && gone.iter().any(|g| g.0 == *s));
        (gone, selected, successor(tree, handle))
    });
    let lit = |ctx: &ApiContext, memory: &mut dyn GuestMemory, item: u32, on: bool| {
        if let Some(state) = with_tree(ctx, hwnd, |tree| tree.items.get(&item).map(|i| i.state)) {
            change_state(ctx, memory, hwnd, item, if on { state | TVIS_SELECTED } else { state & !TVIS_SELECTED }, true);
        }
    };
    if let Some(selected) = selected.filter(|&s| s != handle) {
        lit(ctx, memory, selected, false);
        lit(ctx, memory, handle, true);
    }
    tell_deleted(ctx, memory, hwnd, &gone);
    if selected.is_some() {
        lit(ctx, memory, handle, false);
    }
    with_tree(ctx, hwnd, |tree| {
        let going = rows_under(tree, handle, true);
        rescan_if_widest(tree, style, &going);
        delete(tree, handle);
    });
    if selected.is_none() || next == 0 {
        return;
    }
    if quiet {
        with_tree(ctx, hwnd, |tree| tree.selected = next);
        lit(ctx, memory, next, true);
    } else {
        select(ctx, memory, hwnd, next, 0);
    }
}

/// Select `handle`; false when the parent refused TVN_SELCHANGING
/// (TVM_SELECTITEM then answers 0: tv2222, "(refused) tree
/// TVM_SELECTITEM 9 ptr -> 0").
pub(super) fn select(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, handle: u32, action: u32) -> bool {
    let old = with_tree(ctx, hwnd, |tree| tree.selected);
    if old == handle {
        return true;
    }
    if notify(ctx, memory, hwnd, TVN_SELCHANGINGA, action, old, handle) != 0 {
        return false;
    }
    // Each item's state through change_state: version 6 tells
    // TVN_ITEMCHANGING and TVN_ITEMCHANGED for the old item, then the
    // new (#984; the selection goes on whatever they answer).
    for (item, on) in [(old, false), (handle, true)] {
        if let Some(state) = with_tree(ctx, hwnd, |tree| tree.items.get(&item).map(|i| i.state)) {
            change_state(ctx, memory, hwnd, item, if on { state | TVIS_SELECTED } else { state & !TVIS_SELECTED }, true);
        }
    }
    with_tree(ctx, hwnd, |tree| tree.selected = handle);
    notify(ctx, memory, hwnd, TVN_SELCHANGEDA, action, old, handle);
    invalidate(ctx, hwnd);
    true
}

/// What Left or Right does to the selected item.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Sideways {
    Expand,
    Collapse,
    Select(u32),
    Nothing,
}

/// The arrow key along the row. `inward` (Right; Left in a mirrored
/// tree, whose items start at its right) expands a collapsed item and
/// from an expanded one goes to its first child; the other key
/// collapses an expanded item and from a collapsed one, or a leaf, goes
/// to its parent. Windows Server 2022 and 2025 (the MIRROR guest's run
/// 50469810356, #845), a root with one leaf, the root selected: Right,
/// Right, Left, Left, Left, Right give expanded, the leaf, the root,
/// collapsed, nothing, expanded; in a WS_EX_LAYOUTRTL window Left,
/// Left, Right give the same and Right does nothing at first.
pub(super) fn sideways(tree: &TreeView, selected: u32, inward: bool) -> Sideways {
    let Some(item) = tree.items.get(&selected) else { return Sideways::Nothing };
    let expanded = item.state & TVIS_EXPANDED != 0;
    if inward {
        if expanded {
            item.children.first().map_or(Sideways::Nothing, |&child| Sideways::Select(child))
        } else if item.with_children() {
            Sideways::Expand
        } else {
            Sideways::Nothing
        }
    } else if expanded && !item.children.is_empty() {
        Sideways::Collapse
    } else if item.parent != 0 {
        Sideways::Select(item.parent)
    } else {
        Sideways::Nothing
    }
}

const TVE_COLLAPSERESET: u32 = 0x8000;

/// Whether `item` lies strictly under `ancestor`.
fn is_descendant(tree: &TreeView, ancestor: u32, mut item: u32) -> bool {
    while let Some(parent) = tree.items.get(&item).map(|i| i.parent).filter(|&p| p != 0) {
        if parent == ancestor {
            return true;
        }
        item = parent;
    }
    false
}

/// Move the selection onto `target` without `TVN_SELCHANGING` or
/// `TVN_SELCHANGED` (version 6 still tells `TVN_ITEMCHANGINGW` and
/// `TVN_ITEMCHANGEDW` for both items), as Windows does when collapsing
/// an item whose descendant holds the selection (`tve2977.c`, "selection").
fn move_selection_quiet(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, from: u32, target: u32) {
    for (item, on) in [(from, false), (target, true)] {
        if let Some(state) = with_tree(ctx, hwnd, |tree| tree.items.get(&item).map(|i| i.state)) {
            change_state(ctx, memory, hwnd, item, if on { state | TVIS_SELECTED } else { state & !TVIS_SELECTED }, true);
        }
    }
    with_tree(ctx, hwnd, |tree| tree.selected = target);
}

/// TVE_COLLAPSE 1, TVE_EXPAND 2, TVE_TOGGLE 3, TVE_COLLAPSERESET 0x8000.
pub(super) fn expand(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, handle: u32, how: u32) -> u32 {
    expand_told(ctx, memory, hwnd, handle, how, false)
}

/// `expand`, by the mouse or a key, or by TVM_EXPAND (`by_message`),
/// which tells the parent nothing of an item that was expanded before
/// (TVIS_EXPANDEDONCE) nor of any collapse. What Windows does (#2235,
/// #2977; tv2222, run 51849997690; tve2977, run 53277528591):
///
/// * the item has TVIS_EXPANDEDONCE only after TVN_ITEMEXPANDED the
///   first time ("TVN_ITEMEXPANDEDA action 2 ... new root mask 3e state
///   20", then "states root 60/1");
/// * an item given cChildren that has no children when TVN_ITEMEXPANDING
///   comes back is not expanded: nothing more is told and TVM_EXPAND
///   answers 0 ("TVN_ITEMEXPANDINGA action 2 ... new other mask 7e state
///   0", "tree TVM_EXPAND 2 ptr -> 0", "other 0/1"; a click on its button
///   the same);
/// * collapsing an item without child items answers 0 and changes nothing;
///   collapsing an expanded item whose descendant holds the selection moves
///   the selection onto the item without TVN_SELCHANGING/TVN_SELCHANGED;
/// * TVE_COLLAPSERESET (with TVE_COLLAPSE, or TVE_TOGGLE on an expanded
///   item) deletes every descendant (TVN_DELETEITEM, children before their
///   parent), clears TVIS_EXPANDED and TVIS_EXPANDEDONCE, leaves
///   cChildren = 1, and answers 1 if the item was expanded before else 0.
pub(super) fn expand_told(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, handle: u32, how: u32, by_message: bool) -> u32 {
    if by_message && handle == TVI_ROOT {
        let want = match how & 3 {
            1 | 3 => false,
            2 => return 1,
            _ => return 0,
        };
        if !want && how & TVE_COLLAPSERESET != 0 {
            if with_tree(ctx, hwnd, |tree| tree.roots.is_empty()) {
                return 0;
            }
            delete_all(ctx, memory, hwnd, false);
            with_tree(ctx, hwnd, |tree| {
                tree.rescan = true;
                tree.items.clear();
                tree.roots.clear();
                tree.selected = 0;
                tree.top = 0;
                tree.insert_mark = 0;
                tree.drop = 0;
            });
            sync_scroll(ctx, memory, hwnd);
            invalidate(ctx, hwnd);
            return 1;
        }
        return 0;
    }
    let Some((expanded, once)) = with_tree(ctx, hwnd, |tree| tree.items.get(&handle).map(|i| (i.state & TVIS_EXPANDED != 0, i.state & TVIS_EXPANDEDONCE != 0))) else {
        return 0;
    };
    let want = match how & 3 {
        1 => false,
        2 => true,
        3 => !expanded,
        _ => return 0,
    };
    let reset = !want && how & TVE_COLLAPSERESET != 0;
    if want && expanded && (once || !by_message) {
        return 1;
    }
    // An item whose cChildren is the parent's to say (I_CHILDRENCALLBACK)
    // is asked first, and answered none it is neither expanded nor
    // collapsed and nothing is told, whatever is under it (#2305, #2977).
    if with_tree(ctx, hwnd, |tree| tree.items.get(&handle).is_some_and(|i| i.callback & TVIF_CHILDREN != 0)) {
        dispinfo(ctx, memory, hwnd, handle, TVIF_CHILDREN);
        if !with_tree(ctx, hwnd, |tree| tree.items.get(&handle).is_some_and(|i| i.has_children)) {
            return 0;
        }
    }
    if !want {
        if with_tree(ctx, hwnd, |tree| tree.items.get(&handle).is_none_or(|i| i.children.is_empty())) {
            return 0;
        }
        if !expanded && !reset {
            return 0;
        }
        if expanded {
            if !by_message && notify(ctx, memory, hwnd, TVN_ITEMEXPANDINGA, 1, 0, handle) != 0 {
                return 0;
            }
            let style = style(ctx, hwnd);
            let moved_sel = with_tree(ctx, hwnd, |tree| {
                let going = rows_under(tree, handle, false);
                rescan_if_widest(tree, style, &going);
                if let Some(item) = tree.items.get_mut(&handle) {
                    item.state &= !TVIS_EXPANDED;
                }
                let sel = tree.selected;
                (sel != 0 && sel != handle && is_descendant(tree, handle, sel)).then_some(sel)
            });
            if let Some(sel) = moved_sel {
                move_selection_quiet(ctx, memory, hwnd, sel, handle);
            }
            if !by_message {
                notify(ctx, memory, hwnd, TVN_ITEMEXPANDEDA, 1, 0, handle);
            }
            with_tree(ctx, hwnd, |tree| {
                if let Some(item) = tree.items.get_mut(&handle) {
                    item.state |= TVIS_EXPANDEDONCE;
                }
            });
        }
        if reset {
            if expanded && with_tree(ctx, hwnd, |tree| tree.items.get(&handle).is_some_and(|i| i.callback & TVIF_CHILDREN != 0)) {
                dispinfo(ctx, memory, hwnd, handle, TVIF_CHILDREN);
            }
            let moved_sel = with_tree(ctx, hwnd, |tree| {
                let sel = tree.selected;
                (sel != 0 && sel != handle && is_descendant(tree, handle, sel)).then_some(sel)
            });
            if let Some(sel) = moved_sel {
                move_selection_quiet(ctx, memory, hwnd, sel, handle);
            }
            let style = style(ctx, hwnd);
            let (gone, going_rows) = with_tree(ctx, hwnd, |tree| {
                let mut gone = Vec::new();
                if let Some(item) = tree.items.get(&handle) {
                    for &child in &item.children.clone() {
                        going(tree, child, &mut gone);
                    }
                }
                (gone, rows_under(tree, handle, false))
            });
            tell_deleted(ctx, memory, hwnd, &gone);
            if ctx.shared.borrow().gui.window(hwnd).is_none() {
                return 0;
            }
            for &(dead, _) in &gone {
                if let Some(state) = with_tree(ctx, hwnd, |tree| tree.items.get(&dead).map(|i| i.state)).filter(|&s| s & TVIS_SELECTED != 0) {
                    change_state(ctx, memory, hwnd, dead, state & !TVIS_SELECTED, true);
                }
            }
            with_tree(ctx, hwnd, |tree| {
                rescan_if_widest(tree, style, &going_rows);
                let children = tree.items.get(&handle).map(|i| i.children.clone()).unwrap_or_default();
                for child in children {
                    delete(tree, child);
                }
                if let Some(item) = tree.items.get_mut(&handle) {
                    item.state &= !(TVIS_EXPANDED | TVIS_EXPANDEDONCE);
                    item.has_children = true;
                    item.set_callback(TVIF_CHILDREN, false);
                }
            });
        }
        sync_scroll(ctx, memory, hwnd);
        invalidate(ctx, hwnd);
        return u32::from(expanded);
    }
    let told = !(by_message && once);
    if told && notify(ctx, memory, hwnd, TVN_ITEMEXPANDINGA, 2, 0, handle) != 0 {
        return 0;
    }
    if with_tree(ctx, hwnd, |tree| tree.items.get(&handle).is_none_or(|i| i.has_children && i.children.is_empty())) {
        return 0;
    }
    with_tree(ctx, hwnd, |tree| {
        if let Some(item) = tree.items.get_mut(&handle) {
            item.state |= TVIS_EXPANDED;
        }
    });
    // The rows it brings: their callback texts asked for, between the
    // two notifications (tv2305: "TVN_ITEMEXPANDINGA ... new kids",
    // "TVN_GETDISPINFOA item under mask 1", "TVN_ITEMEXPANDEDA").
    let brought = if !expanded { with_tree(ctx, hwnd, |tree| rows_under(tree, handle, false)) } else { Vec::new() };
    for &(row, _) in &brought {
        dispinfo(ctx, memory, hwnd, row, TVIF_TEXT);
    }
    if told {
        notify(ctx, memory, hwnd, TVN_ITEMEXPANDEDA, 2, 0, handle);
    }
    // Expanded once, it keeps TVIS_EXPANDEDONCE (tree984: 1060,
    // collapsed 1040), from after TVN_ITEMEXPANDED on.
    with_tree(ctx, hwnd, |tree| {
        if let Some(item) = tree.items.get_mut(&handle) {
            item.state |= TVIS_EXPANDEDONCE;
        }
    });
    sync_scroll(ctx, memory, hwnd);
    // The tree scrolls up to show what the item brought, as far as the
    // item stays on the first row; never down (#2305; tv2305, "expand",
    // ten rows fit: r8 on row 8 with three children "scroll 2 first
    // r2", r10 with twenty "scroll 10 first r10", r2 on the first row
    // "scroll 2", by TVM_EXPAND, a click on the button and Right alike).
    if !expanded {
        let page = ctx.shared.borrow().gui.window(hwnd).map_or(1, |w| w.scroll[1].3 as usize).max(1);
        let moved = with_tree(ctx, hwnd, |tree| {
            let Some(at) = rows(tree).iter().position(|r| r.0 == handle) else { return false };
            let top = expanded_top(tree.top, at, brought.len(), page);
            core::mem::replace(&mut tree.top, top) != top
        });
        if moved {
            sync_scroll(ctx, memory, hwnd);
        }
    }
    invalidate(ctx, hwnd);
    1
}

/// The first row shown after the item on row `at` was expanded and
/// brought `brought` rows under it, `page` whole rows fitting, the first
/// row `top` before (see `expand_told`).
pub(super) fn expanded_top(top: usize, at: usize, brought: usize, page: usize) -> usize {
    top.max(at.min((at + brought + 1).saturating_sub(page)))
}

pub(super) fn delete(tree: &mut TreeView, handle: u32) {
    let Some(item) = tree.items.remove(&handle) else { return };
    for child in item.children {
        delete(tree, child);
    }
    if let Some(parent) = tree.items.get_mut(&item.parent) {
        parent.children.retain(|&c| c != handle);
    }
    tree.roots.retain(|&c| c != handle);
    if tree.selected == handle {
        tree.selected = 0;
    }
    if tree.insert_mark == handle {
        tree.insert_mark = 0;
    }
    if tree.drop == handle {
        tree.drop = 0;
    }
}

/// Whether an item is on a row: its ancestors all expanded.
pub(super) fn shown(tree: &TreeView, handle: u32) -> bool {
    let mut up = tree.items.get(&handle).map_or(0, |i| i.parent);
    while let Some(item) = tree.items.get(&up) {
        if item.state & TVIS_EXPANDED == 0 {
            return false;
        }
        up = item.parent;
    }
    tree.items.contains_key(&handle)
}

/// Where TVI_SORT puts an item labelled `new` among siblings labelled
/// `siblings` (in their order), as Wine's TREEVIEW_InsertItemT: before
/// the first that lstrcmpW puts after it, after the first equal one, else
/// last (#700, #724).
pub(super) fn sorted_place(siblings: impl IntoIterator<Item = Vec<u16>>, new: &[u16]) -> usize {
    for (i, sibling) in siblings.into_iter().enumerate() {
        match crate::win32::collate::nls::compare(new, &sibling, 0) {
            core::cmp::Ordering::Less => return i,
            core::cmp::Ordering::Equal => return i + 1,
            core::cmp::Ordering::Greater => {}
        }
    }
    usize::MAX
}

/// TVM_SORTCHILDREN and TVM_SORTCHILDRENCB (#724): order `parent`'s
/// children (0 or TVI_ROOT: the top items), stably, by their texts as
/// lstrcmpiW compares them (Wine's TREEVIEW_SortOnName; its tests show
/// Windows keeping "I1" before "i1") or, given `by` (lpfnCompare,
/// lParam), by the program's `compare(lParam1, lParam2, lParamSort)` on
/// their lParams, pointer-sized. Only the children: Windows ignores
/// fRecurse (Wine's tests: the grandchildren keep their order). Items are
/// handles, so the selection, the caret, the expanded state and the
/// children go along with their items; the first visible row stays (as
/// Wine keeps the visible order). FALSE for an item that is not there or
/// has no children, during another sort, when a call fails and when the
/// function changed the children meanwhile (the order is then kept);
/// TRUE otherwise, one child included.
pub(super) fn sort_children(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, parent: u32, by: Option<(u64, u64)>) -> u32 {
    let parent = if parent == TVI_ROOT { 0 } else { parent };
    let children = |tree: &TreeView| if parent == 0 { Some(tree.roots.clone()) } else { tree.items.get(&parent).map(|i| i.children.clone()) };
    // By their texts: a callback's asked of the parent (#733).
    if by.is_none() {
        for child in with_tree(ctx, hwnd, |tree| children(tree).filter(|_| !tree.sorting)).unwrap_or_default() {
            dispinfo(ctx, memory, hwnd, child, TVIF_TEXT);
        }
    }
    let Some((before, keys, params)) = with_tree(ctx, hwnd, |tree| {
        let list = children(tree).filter(|list| !list.is_empty() && !tree.sorting)?;
        let item = |h: &u32| tree.items.get(h);
        let keys: Vec<_> = if by.is_none() { list.iter().map(|h| crate::win32::collate::nls::sort_key(&item(h).map(TreeItem::wide_text).unwrap_or_default(), crate::win32::collate::nls::NORM_IGNORECASE)).collect() } else { Vec::new() };
        let params: Vec<u64> = list.iter().map(|h| item(h).map_or(0, |i| i.lparam)).collect();
        Some((list, keys, params))
    }) else {
        return 0;
    };
    if before.len() < 2 {
        return 1;
    }
    let mut order: Vec<usize> = (0..before.len()).collect();
    let sorted = match by {
        None => crate::win32::listsort::merge_sort::<()>(&mut order, |a, b| Ok(keys[a].cmp(&keys[b]) as i32)),
        Some((compare, lparam_sort)) => {
            with_tree(ctx, hwnd, |tree| tree.sorting = true);
            let x64 = memory.ptr_size() == 8;
            let sorted = crate::win32::listsort::merge_sort(&mut order, |a, b| {
                // The answer is an int, in EAX.
                let answer = if x64 {
                    memory.call_guest_at(compare, &[params[a], params[b], lparam_sort]).map(|r| r as u32)
                } else {
                    memory.call_guest(compare as u32, &[params[a] as u32, params[b] as u32, lparam_sort as u32])
                };
                answer.map(|r| r as i32).ok_or(())
            });
            // The program may have destroyed the tree meanwhile.
            if ctx.shared.borrow().gui.window(hwnd).is_none() {
                return 0;
            }
            with_tree(ctx, hwnd, |tree| tree.sorting = false);
            sorted
        }
    };
    let done = with_tree(ctx, hwnd, |tree| {
        if sorted.is_err() || children(tree).as_ref() != Some(&before) {
            return false;
        }
        let list: Vec<u32> = order.iter().map(|&i| before[i]).collect();
        match tree.items.get_mut(&parent) {
            Some(item) => item.children = list,
            None => tree.roots = list,
        }
        true
    });
    invalidate(ctx, hwnd);
    u32::from(done)
}
