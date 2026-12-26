//! Tests of a tree's items: sorting, callbacks, selection and the keyboard.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::test_support::*;

/// #700: TVI_SORT puts an item before the first sibling lstrcmpW puts
/// after it, in Windows' order: "a" before "B" (case only where
/// nothing else differs), an accented letter beside its letter.
#[test]
fn tvi_sort_inserts_in_lstrcmp_order() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let hwnd = 0x300;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysTreeView32".into(), width: 200, height: 100, ..Default::default() });
    let insert = 0x1_0000;
    let added: [&[u8]; 7] = [b"zebra", b"B", b"\xC9cole", b"a", b"A", b"egg", b"_x"];
    for text in added {
        memory.write_bytes(0x2_0000, &[text, b"\0"].concat());
        for (offset, value) in [(0, TVI_ROOT), (4, TVI_SORT), (8, TVIF_TEXT), (8 + 16, 0x2_0000)] {
            memory.write_u32(insert + offset, value);
        }
        assert_ne!(treeview_proc(&ctx, &mut memory, hwnd, 0x1100, 0, insert), 0);
    }
    let mut shared = ctx.shared.borrow_mut();
    let tree = &shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().tree_views[&hwnd];
    let texts: Vec<String> = tree.roots.iter().map(|r| String::from_utf16_lossy(&tree.items[r].text)).collect();
    assert_eq!(texts, ["_x", "a", "A", "B", "\u{C9}cole", "egg", "zebra"]);
}

/// Wine's fill_treeview_sort_test: "root" with "Wasp" (its children
/// "Vacuum", "Ocelot") and "Caribou" ("Newspaper", "Litter bin").
fn fill_sort_test(program: &mut Program) -> (u32, u32, u32) {
    program.send(0x1101, 0, 0);
    let root = program.insert(TVI_ROOT, TVI_LAST, "root", 0);
    let wasp = program.insert(root, TVI_LAST, "Wasp", 0);
    let caribou = program.insert(root, TVI_LAST, "Caribou", 0);
    program.insert(wasp, TVI_LAST, "Vacuum", 0);
    program.insert(wasp, TVI_LAST, "Ocelot", 0);
    program.insert(caribou, TVI_LAST, "Newspaper", 0);
    program.insert(caribou, TVI_LAST, "Litter bin", 0);
    (root, wasp, caribou)
}

/// #724, Wine's test_TVM_SORTCHILDREN (it passes on Windows): an
/// empty tree and an item without children are FALSE; NULL and
/// TVI_ROOT sort the top items (one here: TRUE, nothing moves); an
/// item's children are sorted by lstrcmpiW, stably ("I1" stays before
/// "i1"), and only they: fRecurse changes nothing, the grandchildren
/// keep their order. One child is TRUE; an unknown item FALSE. Both
/// layouts.
#[test]
fn sortchildren_orders_the_children_by_lstrcmpi() {
    for ptr_size in [4, 8] {
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, ptr_size);
        assert_eq!(program.send(0x1113, 0, 0), 0, "{ptr_size}: empty");
        assert_eq!(program.send(0x1113, 0, TVI_ROOT), 0, "{ptr_size}: empty");
        let root = program.insert(TVI_ROOT, TVI_LAST, "root", 0);
        assert_eq!(program.send(0x1113, 0, root), 0, "{ptr_size}: no children");
        assert_eq!(program.send(0x1113, 1, root), 0, "{ptr_size}: no children");
        let all = |program: &Program, root: u32, wasp: u32, caribou: u32| [program.names(0), program.names(root), program.names(wasp), program.names(caribou)].concat().join(",");
        for (wparam, lparam) in [(0, 0), (0, TVI_ROOT), (1, 0), (1, TVI_ROOT)] {
            let (root, wasp, caribou) = fill_sort_test(&mut program);
            assert_eq!(program.send(0x1113, wparam, lparam), 1, "{ptr_size}: {wparam} {lparam:x}");
            assert_eq!(all(&program, root, wasp, caribou), "root,Wasp,Caribou,Vacuum,Ocelot,Newspaper,Litter bin", "{ptr_size}: {wparam} {lparam:x}");
        }
        for wparam in [0, 1] {
            let (root, wasp, caribou) = fill_sort_test(&mut program);
            assert_eq!(program.send(0x1113, wparam, root), 1, "{ptr_size}");
            assert_eq!(all(&program, root, wasp, caribou), "root,Caribou,Wasp,Vacuum,Ocelot,Newspaper,Litter bin", "{ptr_size}: fRecurse {wparam}: the children only");
        }
        program.send(0x1101, 0, 0);
        let root = program.insert(TVI_ROOT, TVI_LAST, "root", 0);
        for text in ["I1", "i1"] {
            program.insert(root, TVI_LAST, text, 0);
        }
        assert_eq!(program.send(0x1113, 1, root), 1);
        assert_eq!(program.names(root), ["I1", "i1"], "{ptr_size}: equal ignoring case, kept");
        for text in ["pear", "Apple", "banana", "apple", "0", "cherry", "coop", "co-op"] {
            program.insert(TVI_ROOT, TVI_LAST, text, 0);
        }
        assert_eq!(program.send(0x1113, 0, TVI_ROOT), 1);
        assert_eq!(program.names(0), ["0", "Apple", "apple", "banana", "cherry", "coop", "co-op", "pear", "root"], "{ptr_size}: Windows' order");
        let one = program.insert(TVI_ROOT, TVI_LAST, "one", 0);
        program.insert(one, TVI_LAST, "only", 0);
        assert_eq!(program.send(0x1113, 0, one), 1, "{ptr_size}: one child");
        assert_eq!(program.send(0x1113, 0, 0x7777), 0, "{ptr_size}: no such item");
    }
}

/// #724: a sort moves items, not their states: the caret (selected
/// item), an expanded item with its children shown under it, and the
/// first visible row stay with their items and places.
#[test]
fn the_caret_and_the_expanded_items_follow_their_items() {
    for ptr_size in [4, 8] {
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, ptr_size);
        let pear = program.insert(TVI_ROOT, TVI_LAST, "pear", 1);
        let fig = program.insert(TVI_ROOT, TVI_LAST, "fig", 2);
        let apple = program.insert(TVI_ROOT, TVI_LAST, "apple", 3);
        let seed = program.insert(pear, TVI_LAST, "seed", 4);
        program.send(0x1102, 2, pear);
        assert_eq!(program.send(0x110B, 9, fig), 1);
        let rows_now = |program: &Program| with_tree(program.ctx, program.hwnd, |tree| rows(tree));
        assert_eq!(rows_now(&program), [(pear, 0), (seed, 1), (fig, 0), (apple, 0)]);
        assert_eq!(program.send(0x1113, 0, TVI_ROOT), 1);
        assert_eq!(rows_now(&program), [(apple, 0), (fig, 0), (pear, 0), (seed, 1)], "{ptr_size}: pear expanded, its child under it");
        assert_eq!(program.send(0x110A, 9, 0), fig, "{ptr_size}: the caret");
        assert_eq!(program.send(0x1127, fig, TVIS_SELECTED), TVIS_SELECTED);
        assert_eq!(program.send(0x1127, pear, TVIS_EXPANDED), TVIS_EXPANDED);
        // By the program's function, the other way round.
        program.answer = |a, b, _| b as i32 - a as i32;
        assert_eq!(program.sort_cb(TVI_ROOT, 0), 1);
        assert_eq!(rows_now(&program), [(apple, 0), (fig, 0), (pear, 0), (seed, 1)], "{ptr_size}: lParams 3, 2, 1 down");
        program.answer = |a, b, _| a as i32 - b as i32;
        assert_eq!(program.sort_cb(0, 0), 1);
        assert_eq!(rows_now(&program), [(pear, 0), (seed, 1), (fig, 0), (apple, 0)], "{ptr_size}");
        assert_eq!(program.send(0x110A, 9, 0), fig, "{ptr_size}: the caret");
    }
}

/// #845: Right expands the selected item, then goes to its first
/// child; Left goes back to the parent, then collapses it. A
/// mirrored tree (WS_EX_LAYOUTRTL), whose items start at its right,
/// has the two keys the other way round. The states are Windows'
/// (the MIRROR guest on Server 2022 and 2025, run 50469810356: "a
/// tree view's keys").
#[test]
fn left_and_right_walk_the_tree_and_a_mirrored_tree_swaps_them() {
    const RIGHT: u32 = 0x27;
    const LEFT: u32 = 0x25;
    // (the key, the root expanded, the leaf selected) after each key.
    let plain = [(RIGHT, true, false), (RIGHT, true, true), (LEFT, true, false), (LEFT, false, false), (LEFT, false, false), (RIGHT, true, false)];
    let mirrored = [(RIGHT, false, false), (RIGHT, false, false), (LEFT, true, false), (LEFT, true, true), (LEFT, true, true), (RIGHT, true, false)];
    for (ex_style, steps) in [(0, plain), (user::rtl::WS_EX_LAYOUTRTL, mirrored)] {
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, 4);
        ctx.shared.borrow_mut().gui.window_mut(program.hwnd).unwrap().ex_style = ex_style;
        let root = program.insert(TVI_ROOT, TVI_LAST, "Root", 1);
        let leaf = program.insert(root, TVI_LAST, "Leaf", 2);
        assert_eq!(program.send(0x110B, 9, root), 1);
        for (at, (key, expanded, on_leaf)) in steps.into_iter().enumerate() {
            program.send(user::WM_KEYDOWN, key, 0);
            assert_eq!(program.send(0x1127, root, TVIS_EXPANDED) != 0, expanded, "ex style {ex_style:#x}, key {at}: expanded");
            assert_eq!(program.send(0x110A, 9, 0), if on_leaf { leaf } else { root }, "ex style {ex_style:#x}, key {at}: the caret");
        }
    }
}

/// #724: a click on a row selects the item drawn there, in the order
/// a sort left: with "banana" selected and the top items sorted
/// ("Apple", "apple", "banana", "pear"), banana is the third row and
/// a click on the second row's label selects "apple": the parent is
/// told NM_CLICK, then TVN_SELCHANGING and TVN_SELCHANGED (TVC_BYMOUSE,
/// the old item, the new one; the W codes to a Unicode parent, as
/// WinForms is), as tree984.c's real click on a label showed on
/// Windows (#984). A click on the selected row tells NM_CLICK
/// alone. Both layouts.
#[test]
fn a_click_on_a_row_selects_the_item_drawn_there_and_tells_the_parent() {
    for (ptr_size, wide) in [(4, false), (4, true), (8, true)] {
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, ptr_size);
        program.parented(wide);
        let pear = program.insert(TVI_ROOT, TVI_LAST, "pear", 1);
        let big = program.insert(TVI_ROOT, TVI_LAST, "Apple", 2);
        let banana = program.insert(TVI_ROOT, TVI_LAST, "banana", 3);
        let apple = program.insert(TVI_ROOT, TVI_LAST, "apple", 4);
        assert_eq!(program.send(0x110B, 9, banana), 1);
        assert_eq!(program.send(0x1113, 0, TVI_ROOT), 1);
        assert_eq!(program.names(0), ["Apple", "apple", "banana", "pear"], "{ptr_size}");
        let height = program.send(0x111C, 0, 0) as i32;
        let label = |program: &mut Program, handle: u32| {
            let rect = 0x1_1000;
            program.write_ptr(rect, u64::from(handle));
            assert_eq!(program.send(0x1104, 1, rect), 1, "TVM_GETITEMRECT");
            [0, 4, 8, 12].map(|i| program.read_u32(rect + i).unwrap() as i32)
        };
        assert_eq!(label(&mut program, banana)[1], 2 * height, "{ptr_size}: the caret's row follows its item");
        let [left, top, _, bottom] = label(&mut program, apple);
        assert_eq!((top, bottom), (height, 2 * height), "{ptr_size}: the second row");
        program.told.clear();
        let at = ((left + 2) as u32) | (((top + bottom) / 2) as u32) << 16;
        program.send(user::WM_LBUTTONDOWN, 1, at);
        assert_eq!(program.send(0x110A, 9, 0), apple, "{ptr_size}: the caret");
        let (changing, changed) = if wide { (-450, -451) } else { (-401, -402) };
        assert_eq!(program.told, [(-2, 0, 0, 0), (changing, 1, banana, apple), (changed, 1, banana, apple)], "{ptr_size}, wide {wide}");
        assert_eq!(program.send(0x1127, banana, TVIS_SELECTED), 0, "{ptr_size}: the old one no longer");
        program.told.clear();
        program.send(user::WM_LBUTTONDOWN, 1, at);
        assert_eq!(program.told, [(-2, 0, 0, 0)], "{ptr_size}: NM_CLICK alone");
        let _ = (pear, big);
    }
}

/// #724, Wine's TREEVIEW_InsertItemT: TVI_SORT walks the siblings in
/// their order and goes before the first lstrcmpW puts after the new
/// one, or after the first equal one (not after all of them).
#[test]
fn tvi_sort_goes_after_the_first_equal_sibling() {
    let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let place = |siblings: &[&str], new: &str| sorted_place(siblings.iter().map(|s| wide(s)), &wide(new));
    assert_eq!(place(&["b", "a", "b"], "b"), 1);
    assert_eq!(place(&["c", "a"], "b"), 0, "before the first after it, unsorted or not");
    assert_eq!(place(&["a", "b"], "c"), usize::MAX, "last");
    assert_eq!(place(&["Apple", "apple"], "apple"), 0, "lstrcmpW: \"apple\" before \"Apple\"");
    assert_eq!(place(&[], "x"), usize::MAX);
    for ptr_size in [4, 8] {
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, ptr_size);
        for (text, lparam) in [("b", 1), ("a", 2), ("b", 3)] {
            program.insert(TVI_ROOT, TVI_LAST, text, lparam);
        }
        program.insert(TVI_ROOT, TVI_SORT, "b", 4);
        let params = with_tree(&ctx, program.hwnd, |tree| tree.roots.iter().map(|h| tree.items[h].lparam).collect::<Vec<_>>());
        assert_eq!(params, [1, 4, 2, 3], "{ptr_size}");
    }
}

/// #724: TVM_SORTCHILDRENCB calls the program's function with two
/// children's lParams and lParamSort, in full in a 64-bit process,
/// and orders them by its answers, stably; an item's children as the
/// top items. TVM_GETITEM gives the lParam back in full.
#[test]
fn sortchildrencb_orders_by_the_programs_function() {
    for ptr_size in [4u32, 8] {
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, ptr_size);
        // Above 4 GiB in a 64-bit process.
        let high = if ptr_size == 8 { 1u64 << 33 } else { 0 };
        let sort = if ptr_size == 8 { 0x1_0000_0005 } else { 5 };
        let parent = program.insert(TVI_ROOT, TVI_LAST, "parent", 0);
        for (text, key) in [("w", 30), ("x", 10), ("y", 20), ("z", 10)] {
            program.insert(parent, TVI_LAST, text, high | key);
        }
        program.answer = |a, b, _| (a as u32) as i32 - (b as u32) as i32;
        assert_eq!(program.sort_cb(parent, sort), 1, "{ptr_size}");
        assert_eq!(program.names(parent), ["x", "z", "y", "w"], "{ptr_size}");
        assert!(!program.calls.is_empty());
        assert!(program.calls.iter().all(|&(a, b, s)| [10, 20, 30].map(|k| high | k).contains(&a) && [10, 20, 30].map(|k| high | k).contains(&b) && s == sort), "{ptr_size}: {:x?}", program.calls);
        // TVM_GETITEMA with TVIF_PARAM.
        let first = program.send(0x110A, 4, parent);
        let item = 0x1_2000;
        let view = View::new(&program, &TVITEM, item);
        view.set(&mut program, 0, TVIF_PARAM);
        view.set(&mut program, 1, first);
        assert_eq!(program.send(0x110C, 0, item), 1);
        assert_eq!(view.get(&mut program, 9), high | 10, "{ptr_size}");
        // The top items.
        program.insert(TVI_ROOT, TVI_LAST, "top", 0);
        program.answer = |a, b, _| (b as u32) as i32 - (a as u32) as i32;
        program.calls.clear();
        assert_eq!(program.sort_cb(TVI_ROOT, 0), 1);
        assert_eq!(program.calls.len(), 1, "{ptr_size}: two top items, one question");
    }
}

/// #724: a sort survives the program's function: one answering
/// "after" whatever it is asked ends in a bounded number of calls with
/// every child once; a call that fails keeps the order (FALSE); no
/// TVSORTCB, no function and an unknown parent are FALSE without a
/// call. A sort from inside the function fails (the outer one goes
/// on); deleting or adding a child, or destroying the tree,
/// meanwhile makes the sort FALSE with the tree as the program left
/// it.
#[test]
fn a_sort_survives_the_programs_function() {
    for ptr_size in [4, 8] {
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, ptr_size);
        let parent = program.insert(TVI_ROOT, TVI_LAST, "parent", 0);
        let labels: Vec<String> = (0..50).map(|i| format!("{i:02}")).collect();
        let children: Vec<u32> = labels.iter().enumerate().map(|(i, label)| program.insert(parent, TVI_LAST, label, i as u64)).collect();
        program.answer = |_, _, _| 1;
        assert_eq!(program.sort_cb(parent, 0), 1);
        assert!(program.calls.len() <= 50 * 6, "{ptr_size}: {} calls", program.calls.len());
        let mut after = program.names(parent);
        after.sort();
        assert_eq!(after, labels, "{ptr_size}: each child once");
        let before = program.names(parent);
        program.calls.clear();
        program.answer = |a, b, _| a as i32 - b as i32;
        program.fails_at = 3;
        assert_eq!(program.sort_cb(parent, 0), 0, "{ptr_size}: a call failed");
        assert_eq!(program.names(parent), before, "{ptr_size}: kept");
        program.fails_at = usize::MAX;
        assert_eq!(program.sort_cb(parent, 0), 1, "{ptr_size}: the sort ended");
        assert_eq!(program.names(parent), labels, "{ptr_size}");
        program.calls.clear();
        assert_eq!(program.send(0x1115, 0, 0), 0, "{ptr_size}: no TVSORTCB");
        assert_eq!(program.sort_cb(0x7777, 0), 0, "{ptr_size}: no such parent");
        let block = 0x1_1000;
        let size = program.ptr_size;
        program.write_ptr(block, u64::from(parent));
        program.write_ptr(block + size, 0);
        assert_eq!(program.send(0x1115, 0, block), 0, "{ptr_size}: no function");
        assert!(program.calls.is_empty());
        // A sort from inside: FALSE; the outer one sorts.
        program.answer = |a, b, _| b as i32 - a as i32;
        (program.meanwhile_at, program.meanwhile) = (2, Meanwhile::SortAgain(parent));
        assert_eq!(program.sort_cb(parent, 0), 1, "{ptr_size}");
        assert_eq!(program.inner, Some(0), "{ptr_size}: a sort during a sort");
        assert_eq!(program.names(parent).first().map(String::as_str), Some("49"));
        // Deleting a child meanwhile.
        program.calls.clear();
        (program.meanwhile_at, program.meanwhile) = (3, Meanwhile::Delete(children[7]));
        let before: Vec<String> = program.names(parent).into_iter().filter(|l| l != "07").collect();
        assert_eq!(program.sort_cb(parent, 0), 0, "{ptr_size}: the children changed");
        assert_eq!(program.names(parent), before, "{ptr_size}: as the program left them");
        program.calls.clear();
        (program.meanwhile_at, program.meanwhile) = (3, Meanwhile::Insert(parent));
        assert_eq!(program.sort_cb(parent, 0), 0, "{ptr_size}: a child added");
        assert_eq!(program.names(parent).last().map(String::as_str), Some("new"));
        program.calls.clear();
        (program.meanwhile_at, program.meanwhile) = (3, Meanwhile::Destroy);
        assert_eq!(program.sort_cb(parent, 0), 0, "{ptr_size}: destroyed");
        assert!(!ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().tree_views.contains_key(&program.hwnd), "{ptr_size}: nothing left of it");
    }
}

/// #735: a tree tells a parent that takes Unicode with the W codes
/// (TVN_SELCHANGEDW -451, TVN_ITEMEXPANDINGW -454, ...), an ANSI one
/// with the A codes; NM_CLICK and TVN_KEYDOWN have one code.
#[test]
fn a_unicode_parent_hears_the_w_codes() {
    assert_eq!(notify_code(TVN_SELCHANGEDA, true) as i32, -451);
    assert_eq!(notify_code(TVN_SELCHANGINGA, true) as i32, -450);
    assert_eq!(notify_code(TVN_ITEMEXPANDINGA, true) as i32, -454);
    assert_eq!(notify_code(TVN_ITEMEXPANDEDA, true) as i32, -455);
    assert_eq!(notify_code(TVN_SELCHANGEDA, false), TVN_SELCHANGEDA);
    for code in [NM_CLICK, NM_DBLCLK, TVN_KEYDOWN] {
        assert_eq!(notify_code(code, true), code);
    }
}

/// #733, Wine's test_callback: an item inserted with
/// LPSTR_TEXTCALLBACK (or a NULL pszText) has the text its parent
/// gives when asked, TVN_GETDISPINFOA to an ANSI window, W to a
/// Unicode one, with TVIF_TEXT and the item: TVM_GETITEM(A/W)
/// returns it, TVM_SORTCHILDREN and TVI_SORT order by it (the
/// inserted item's asked first). Asked each time, until the answer
/// says TVIF_DI_SETITEM; a text set later is the item's own. Both
/// layouts.
#[test]
fn callback_texts_are_asked_of_the_parent() {
    for ptr_size in [4, 8] {
        for wide in [false, true] {
            let ctx = ApiContext::default();
            let mut program = Program::new(&ctx, ptr_size);
            program.parented(wide);
            let code = if wide { TVN_GETDISPINFOW } else { TVN_GETDISPINFOA };
            let items: Vec<u32> = (0..3).map(|_| program.insert_callback(TVI_ROOT, TVI_LAST)).collect();
            for (&item, text) in items.iter().zip(["pear", "Apple", "banana"]) {
                program.answers.insert(item, (text, 0, 0, false));
            }
            let case = format!("{ptr_size} {wide}");
            // (Each row's text was asked for as it was inserted, #2305.)
            assert_eq!(program.asked, items.iter().map(|&item| (code, item, TVIF_TEXT)).collect::<Vec<_>>(), "{case}: asked as inserted");
            program.asked.clear();
            assert_eq!(program.get(items[0], TVIF_TEXT, wide).0, "pear", "{case}");
            assert_eq!(program.asked, [(code, items[0], TVIF_TEXT)], "{case}");
            assert_eq!(program.get(items[0], TVIF_TEXT, !wide).0, "pear", "{case}: the other kind of TVM_GETITEM");
            assert_eq!(program.asked.len(), 2, "{case}: asked again");
            // An item with its own text is not asked about.
            let own = program.insert(TVI_ROOT, TVI_LAST, "cherry", 0);
            program.asked.clear();
            assert_eq!(program.get(own, TVIF_TEXT, wide).0, "cherry", "{case}");
            assert!(program.asked.is_empty(), "{case}");
            assert_eq!(program.send(0x1113, 0, TVI_ROOT), 1, "{case}");
            assert_eq!(program.names(0), ["Apple", "banana", "cherry", "pear"], "{case}: sorted by the parent's texts");
            assert_eq!(program.asked.iter().filter(|a| a.2 == TVIF_TEXT).count(), 3, "{case}: each callback asked");
            // TVI_SORT: the new item's text, then its siblings' until
            // its place.
            let next = program.ctx.shared.borrow().gui.ext.get::<crate::win32::comctl32::Controls>().tree_views[&program.hwnd].next;
            program.answers.insert(next, ("avocado", 0, 0, false));
            program.asked.clear();
            assert_eq!(program.insert_callback(TVI_ROOT, TVI_SORT), next, "{case}");
            assert_eq!(program.names(0), ["Apple", "avocado", "banana", "cherry", "pear"], "{case}");
            let asked: Vec<u32> = program.asked.iter().map(|a| a.1).collect();
            assert_eq!(asked, [next, items[1], items[2], next], "{case}: stops at its place, and the new row's text is asked for");
            // TVIF_DI_SETITEM: kept, asked no more.
            program.answers.insert(items[0], ("plum", 0, 0, true));
            program.asked.clear();
            assert_eq!(program.get(items[0], TVIF_TEXT, wide).0, "plum", "{case}");
            program.answers.insert(items[0], ("other", 0, 0, true));
            assert_eq!(program.get(items[0], TVIF_TEXT, wide).0, "plum", "{case}");
            assert_eq!(program.asked.len(), 1, "{case}: once");
            // A text of its own set (TVM_SETITEMA) ends the callback;
            // NULL starts one.
            let set = |program: &mut Program, item: u32, text: u32| {
                let block = 0x1_4000;
                let view = View::new(program, &TVITEM, block);
                for (field, value) in [(0, TVIF_TEXT), (1, item), (4, text)] {
                    view.set(program, field, value);
                }
                program.write_bytes(0x1_5000, b"fig\0");
                assert_eq!(program.send(0x110D, 0, block), 1);
            };
            set(&mut program, items[1], 0x1_5000);
            program.asked.clear();
            assert_eq!(program.get(items[1], TVIF_TEXT, wide).0, "fig", "{case}");
            assert!(program.asked.is_empty(), "{case}");
            set(&mut program, items[1], 0);
            assert_eq!(program.get(items[1], TVIF_TEXT, wide).0, "Apple", "{case}: NULL is a callback");
        }
    }
}

/// #733: I_IMAGECALLBACK and I_CHILDRENCALLBACK are asked with
/// TVIF_IMAGE and TVIF_CHILDREN: TVM_GETITEM returns the answers;
/// painting asks the rows shown for all their callbacks at once
/// (TVIF_TEXT | TVIF_IMAGE | TVIF_SELECTEDIMAGE... as callbacks are)
/// and a cChildren of 1 shows a button though there are no children.
/// A parent that does not answer leaves an empty text and no button.
#[test]
fn image_and_children_callbacks_are_asked_too() {
    for ptr_size in [4, 8] {
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, ptr_size);
        program.parented(false);
        let (a, b) = (program.insert_callback(TVI_ROOT, TVI_LAST), program.insert_callback(TVI_ROOT, TVI_LAST));
        program.answers.insert(a, ("folder", 5, 1, false));
        program.asked.clear();
        assert_eq!(program.get(a, TVIF_IMAGE | TVIF_CHILDREN, false), (String::new(), 5, 1), "{ptr_size}");
        assert_eq!(program.asked, [(TVN_GETDISPINFOA, a, TVIF_IMAGE | TVIF_CHILDREN)], "{ptr_size}");
        program.asked.clear();
        program.send(user::WM_PAINT, 0, 0);
        // (Row by row, and its text once more: #2305, tv2305's "item all
        // mask 63" then "item all mask 1".)
        let all = TVIF_TEXT | TVIF_IMAGE | TVIF_CHILDREN;
        assert_eq!(program.asked, [(TVN_GETDISPINFOA, a, all), (TVN_GETDISPINFOA, a, TVIF_TEXT), (TVN_GETDISPINFOA, b, all), (TVN_GETDISPINFOA, b, TVIF_TEXT)], "{ptr_size}");
        let tree = with_tree(&ctx, program.hwnd, |tree| tree.clone());
        assert!(tree.items[&a].has_children && !tree.items[&b].has_children, "{ptr_size}");
        assert_eq!((String::from_utf16_lossy(&tree.items[&a].text), tree.items[&a].image, String::from_utf16_lossy(&tree.items[&b].text)), ("folder".to_string(), 5, String::new()), "{ptr_size}");
    }
}

/// #733, Wine's TREEVIEW_ProcessLetterKeys: typed characters select
/// the next row (expanded children included) whose text starts with
/// them, case ignored, a callback's text asked; quick ones add up, a
/// pause starts again; one character searches after the selection
/// and wraps round; the same one typed quickly steps through the rows
/// starting with it; a space is not searched for.
#[test]
fn typed_characters_select_the_row_they_start() {
    let ctx = ApiContext::default();
    let mut program = Program::new(&ctx, 4);
    program.parented(false);
    let fruit = program.insert(TVI_ROOT, TVI_LAST, "Fruit", 0);
    let kiwi = program.insert(fruit, TVI_LAST, "kiwi", 0);
    let kaki = program.insert_callback(fruit, TVI_LAST);
    program.answers.insert(kaki, ("Kaki", 0, 0, false));
    let keel = program.insert(TVI_ROOT, TVI_LAST, "keel", 0);
    program.send(0x1102, 2, fruit);
    let hwnd = program.hwnd;
    let caret = |program: &mut Program| program.send(0x110A, 9, 0);
    let key = |program: &mut Program, ch: u8, at: u64| letter_key(&ctx, program, hwnd, u32::from(ch), at);
    key(&mut program, b'k', 1000);
    assert_eq!(caret(&mut program), kiwi, "the first k");
    key(&mut program, b'k', 2000);
    assert_eq!(caret(&mut program), kaki, "the next k, after a pause: the parent's text");
    key(&mut program, b'K', 3000);
    assert_eq!(caret(&mut program), keel);
    key(&mut program, b'k', 4000);
    assert_eq!(caret(&mut program), kiwi, "round again");
    key(&mut program, b'k', 4100);
    assert_eq!(caret(&mut program), kaki, "k k quickly: the next k");
    key(&mut program, b'f', 5000);
    key(&mut program, b'r', 5100);
    assert_eq!(caret(&mut program), fruit, "fr");
    key(&mut program, b'k', 6000);
    key(&mut program, b'e', 6100);
    assert_eq!(caret(&mut program), keel, "ke");
    key(&mut program, b' ', 7000);
    key(&mut program, b'z', 8000);
    assert_eq!(caret(&mut program), keel, "nothing starts with z");
}

::std::thread_local! {
    /// The calls of a comparison function that answers by a counter.
    static COUNTED: core::cell::Cell<i32> = const { core::cell::Cell::new(0) };
}

/// What TVSORT.EXE and TVSORT32.EXE (tvsort.c until #1048, #724)
/// print of their first tree, line by line as on Windows (the
/// comments quote them): "Fruit" with "pear", "Apple", "banana" ("z",
/// "a"), "apple", "0", "cherry", then "Animals" with "cat", each
/// lParam a key (above 4 GiB in the 64-bit program); banana selected.
/// TVM_SORTCHILDREN, TVI_SORT, TVM_SORTCHILDRENCB down and up, the
/// caret staying on banana, whose label is in the fifth row and
/// cherry's in the eighth, where a click selects cherry. Both
/// layouts.
#[test]
fn tvsorts_tree_sorts_as_on_windows() {
    for ptr_size in [4u32, 8] {
        let high: u64 = if ptr_size == 8 { 1 << 40 } else { 0 };
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, ptr_size);
        let fruit = program.insert(TVI_ROOT, TVI_LAST, "Fruit", high);
        let items: Vec<u32> = [("pear", 6), ("Apple", 2), ("banana", 3), ("apple", 1), ("0", 7), ("cherry", 4)].into_iter().map(|(name, key)| program.insert(fruit, TVI_LAST, name, high | key)).collect();
        let (banana, cherry) = (items[2], items[5]);
        program.insert(banana, TVI_LAST, "z", high | 2);
        program.insert(banana, TVI_LAST, "a", high | 1);
        let animals = program.insert(TVI_ROOT, TVI_LAST, "Animals", high);
        program.insert(animals, TVI_LAST, "cat", high);
        program.send(0x1102, 2, fruit);
        program.send(0x1102, 2, banana);
        program.send(0x110B, 9, banana);
        let caret = |program: &mut Program| program.send(0x110A, 9, 0);
        assert_eq!(whole(&mut program), "Fruit(pear Apple banana(z a) apple 0 cherry) Animals(cat)", "{ptr_size}: before");
        // "children 1: ...": lstrcmpiW, stable, banana's children
        // kept though fRecurse is TRUE; "caret banana".
        assert_eq!(program.send(0x1113, 1, fruit), 1, "{ptr_size}");
        assert_eq!(whole(&mut program), "Fruit(0 Apple apple banana(z a) cherry pear) Animals(cat)", "{ptr_size}: children");
        assert_eq!(caret(&mut program), banana, "{ptr_size}: caret banana");
        // "roots 1: ...", "leaf 0".
        assert_eq!(program.send(0x1113, 0, TVI_ROOT), 1, "{ptr_size}");
        assert_eq!(whole(&mut program), "Animals(cat) Fruit(0 Apple apple banana(z a) cherry pear)", "{ptr_size}: roots");
        assert_eq!(program.send(0x1113, 0, cherry), 0, "{ptr_size}: leaf");
        // "tvisort ...": lstrcmpW, "apple" before "Apple".
        program.insert(fruit, TVI_SORT, "kiwi", high | 5);
        program.insert(fruit, TVI_SORT, "apple", high | 8);
        assert_eq!(whole(&mut program), "Animals(cat) Fruit(0 apple Apple apple banana(z a) cherry kiwi pear)", "{ptr_size}: tvisort");
        // "cb 0 1: ..." by the keys down, then up; no lParam or
        // lParamSort cut (the guest's BAD count 0).
        program.answer = |a, b, way| {
            let w = if way & 0xFFFF == 1 { 1 } else { -1 };
            w * ((a & 0xFFFF) as i32 - (b & 0xFFFF) as i32)
        };
        for (way, expected) in [(0xFFFF, "Animals(cat) Fruit(apple 0 pear kiwi cherry banana(z a) Apple apple)"), (1, "Animals(cat) Fruit(apple Apple banana(z a) cherry kiwi pear 0 apple)")] {
            program.calls.clear();
            assert_eq!(program.sort_cb(fruit, high | way), 1, "{ptr_size}");
            assert!(!program.calls.is_empty());
            let bad = program.calls.iter().filter(|&&(a, b, sort)| a & !0xFFFF != high || b & !0xFFFF != high || sort != high | way).count();
            assert_eq!(bad, 0, "{ptr_size}: {:x?}", program.calls);
            assert_eq!(whole(&mut program), expected, "{ptr_size}: cb {way:x}");
        }
        assert_eq!(caret(&mut program), banana, "{ptr_size}: caret banana still");
        // "at banana X Y", "at cherry X Y": the fifth and the eighth
        // rows, 16 high; the click on cherry's label: "selected
        // cherry".
        let label = |program: &mut Program, item: u32| {
            let rect = 0x1_6000;
            program.write_ptr(rect, u64::from(item));
            assert_eq!(program.send(0x1104, 1, rect), 1);
            crate::win32::gdi::read_rect(program, rect).unwrap()
        };
        let (b, c) = (label(&mut program, banana), label(&mut program, cherry));
        assert_eq!(((b.top + b.bottom) / 2, (c.top + c.bottom) / 2), (4 * 16 + 8, 7 * 16 + 8), "{ptr_size}");
        let point = ((c.left + c.right) / 2) as u32 | (((c.top + c.bottom) / 2) as u32) << 16;
        program.send(0x0201, 0, point);
        program.send(0x0202, 0, point);
        assert_eq!(caret(&mut program), cherry, "{ptr_size}: selected cherry");
        assert_eq!(whole(&mut program), "Animals(cat) Fruit(apple Apple banana(z a) cherry kiwi pear 0 apple)", "{ptr_size}: final");
    }
}

/// TVSORT's hidden tree (tvsort.c until #1048, #724, #759), 100 x
/// 100: "p" with 20 children, keys 0..19, sorted by functions that
/// do not order: "always 1 20 190", "random 1 20 190" (a running
/// counter), "nested 1 0 21" (a sort from inside fails, the outer one
/// goes on), "deleting 0 20" (a child deleted meanwhile); then
/// "chaosclient W W W CX": its client width collapsed, expanded (the
/// scroll bar at once) and collapsed again. Both layouts.
#[test]
fn tvsorts_hidden_tree_survives_its_callbacks_as_on_windows() {
    for ptr_size in [4u32, 8] {
        let high: u64 = if ptr_size == 8 { 1 << 40 } else { 0 };
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, ptr_size);
        let hwnd = program.hwnd;
        {
            let mut shared = ctx.shared.borrow_mut();
            let window = shared.gui.window_mut(hwnd).unwrap();
            (window.width, window.height) = (100, 100);
        }
        let parent = program.insert(TVI_ROOT, TVI_LAST, "p", high);
        for key in 0..20 {
            program.insert(parent, TVI_LAST, "x", high | key);
        }
        let count_and_sum = |program: &mut Program| {
            let (mut count, mut sum, mut item) = (0, 0, program.send(0x110A, 4, parent));
            while item != 0 {
                count += 1;
                sum += with_tree(&ctx, hwnd, |tree| tree.items[&item].lparam) & 0xFFFF;
                item = program.send(0x110A, 1, item);
            }
            (count, sum)
        };
        program.answer = |_, _, _| 1;
        assert_eq!(program.sort_cb(parent, 0), 1, "{ptr_size}: always");
        assert_eq!(count_and_sum(&mut program), (20, 190), "{ptr_size}: always");
        COUNTED.with(|c| c.set(0));
        program.answer = |_, _, _| {
            COUNTED.with(|c| {
                c.set(c.get() + 1);
                c.get() % 3 - 1
            })
        };
        assert_eq!(program.sort_cb(parent, 0), 1, "{ptr_size}: random");
        assert_eq!(count_and_sum(&mut program), (20, 190), "{ptr_size}: random");
        program.answer = |a, b, _| (a & 0xFFFF) as i32 - (b & 0xFFFF) as i32;
        program.calls.clear();
        (program.meanwhile_at, program.meanwhile) = (1, Meanwhile::SortAgain(parent));
        assert_eq!(program.sort_cb(parent, 0), 1, "{ptr_size}: nested");
        assert_eq!((program.inner, program.send(0x1105, 0, 0)), (Some(0), 21), "{ptr_size}: nested");
        program.calls.clear();
        let first = program.send(0x110A, 4, parent);
        (program.meanwhile_at, program.meanwhile) = (3, Meanwhile::Delete(first));
        assert_eq!(program.sort_cb(parent, 0), 0, "{ptr_size}: deleting");
        assert_eq!(program.send(0x1105, 0, 0), 20, "{ptr_size}: deleting");
        let mut widths = vec![client_size(&ctx, hwnd).0];
        for how in [2, 1] {
            program.send(0x1102, how, parent);
            widths.push(client_size(&ctx, hwnd).0);
        }
        assert_eq!(widths, [100, 100 - user::SCROLL_SIZE, 100], "{ptr_size}: chaosclient");
        assert!(user::SCROLL_SIZE > 0);
    }
}

/// TVSORT's second tree (tvsort.c until #1048, #733), whose texts
/// are all the parent's (LPSTR_TEXTCALLBACK, TVN_GETDISPINFOA by the
/// lParams): "Birds" (cChildren I_CHILDRENCALLBACK, answered 1),
/// "Mammals" (expanded: "zebra", "lion", "Kangaroo") and "Fish"
/// (answered with TVIF_DI_SETITEM). The comments quote the guest's
/// lines. Both layouts.
#[test]
fn tvsorts_callback_tree_sorts_by_its_parents_texts_as_on_windows() {
    for ptr_size in [4u32, 8] {
        let ctx = ApiContext::default();
        let mut program = Program::new(&ctx, ptr_size);
        program.parented(false);
        let hwnd = program.hwnd;
        // The guest's insert_cb: the text a callback, the lParam the
        // key, cChildren the parent's too when asked.
        let insert_cb = |program: &mut Program, parent: u32, after: u32, text: &'static str, key: u64, children: Option<i32>, keep: bool| {
            let next = with_tree(&ctx, hwnd, |tree| tree.next);
            program.answers.insert(next, (text, 0, children.unwrap_or(0), keep));
            let block = 0x1_0000;
            program.write_bytes(block, &[0; 0x80]);
            program.write_ptr(block, u64::from(parent));
            program.write_ptr(block + ptr_size, u64::from(after));
            let item = View::new(program, &TVITEM, block + 2 * ptr_size);
            item.set(program, 0, TVIF_TEXT | TVIF_PARAM | if children.is_some() { TVIF_CHILDREN } else { 0 });
            item.set_wide(program, 4, u64::MAX >> (64 - 8 * ptr_size));
            item.set(program, 8, if children.is_some() { I_CALLBACK as u32 } else { 0 });
            item.set_wide(program, 9, key);
            assert_eq!(program.send(0x1100, 0, block), next);
            next
        };
        let birds = insert_cb(&mut program, TVI_ROOT, TVI_LAST, "Birds", 0, Some(1), false);
        let mammals = insert_cb(&mut program, TVI_ROOT, TVI_LAST, "Mammals", 1, None, false);
        for (key, name) in [(2, "zebra"), (3, "lion"), (4, "Kangaroo")] {
            insert_cb(&mut program, mammals, TVI_LAST, name, key, None, false);
        }
        let fish = insert_cb(&mut program, TVI_ROOT, TVI_LAST, "Fish", 5, None, true);
        program.send(0x1102, 2, mammals);
        assert_eq!(whole(&mut program), "Birds Mammals(zebra lion Kangaroo) Fish", "{ptr_size}: cbbefore");
        // "cbchildren 1: ...", "cbtvisort ...".
        assert_eq!(program.send(0x1113, 0, mammals), 1, "{ptr_size}");
        assert_eq!(whole(&mut program), "Birds Mammals(Kangaroo lion zebra) Fish", "{ptr_size}: cbchildren");
        let koala = insert_cb(&mut program, mammals, TVI_SORT, "koala", 6, None, false);
        assert_eq!(whole(&mut program), "Birds Mammals(Kangaroo koala lion zebra) Fish", "{ptr_size}: cbtvisort");
        // "cbkids 1": Birds' cChildren, the parent's answer.
        assert_eq!(program.get(birds, TVIF_CHILDREN, false).2, 1, "{ptr_size}: cbkids");
        // Birds' label clicked ("cbselected Birds"), then "k" and
        // "ko" typed: Kangaroo, koala.
        let rect = 0x1_6000;
        program.write_ptr(rect, u64::from(birds));
        assert_eq!(program.send(0x1104, 1, rect), 1);
        let r = crate::win32::gdi::read_rect(&mut program, rect).unwrap();
        assert_eq!((r.top + r.bottom) / 2, 8, "{ptr_size}: Birds in the first row");
        let point = ((r.left + r.right) / 2) as u32 | 8 << 16;
        program.send(0x0201, 0, point);
        program.send(0x0202, 0, point);
        let caret = |program: &mut Program| program.send(0x110A, 9, 0);
        assert_eq!(caret(&mut program), birds, "{ptr_size}: cbselected Birds");
        letter_key(&ctx, &mut program, hwnd, u32::from(b'k'), 1000);
        let kangaroo = program.send(0x110A, 4, mammals);
        assert_eq!(caret(&mut program), kangaroo, "{ptr_size}: cbselected Kangaroo");
        letter_key(&ctx, &mut program, hwnd, u32::from(b'o'), 1100);
        assert_eq!(caret(&mut program), koala, "{ptr_size}: cbselected koala");
        program.send(user::WM_PAINT, 0, 0);
        assert_eq!(whole(&mut program), "Birds Mammals(Kangaroo koala lion zebra) Fish", "{ptr_size}: cbfinal");
        // "fish 1": asked once, its answer kept.
        assert_eq!(program.asked.iter().filter(|a| a.1 == fish).count(), 1, "{ptr_size}: fish");
    }
}
