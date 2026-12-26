#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The selected items, and the focused one.
pub(super) fn selection(ctx: &ApiContext, program: &mut Program, list: u32) -> (Vec<usize>, Option<usize>) {
    let count = listview_proc(ctx, program, list, 0x1004, 0, 0) as usize;
    let selected = (0..count).filter(|&i| listview_proc(ctx, program, list, 0x102C, i as u32, LVIS_SELECTED) != 0).collect();
    let focused = listview_proc(ctx, program, list, 0x100C, u32::MAX, 1);
    (selected, (focused != u32::MAX).then_some(focused as usize))
}

/// LVM_SETITEMSTATE(index, LVITEM with state and stateMask).
pub(super) fn set_item_state(ctx: &ApiContext, program: &mut Program, list: u32, index: u32, state: u32, mask: u32) -> u32 {
    let item = 0x5_8000;
    let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, item);
    view.set(program, 3, state);
    view.set(program, 4, mask);
    listview_proc(ctx, program, list, 0x102B, index, item)
}

/// NM_RELEASEDCAPTURE, with which every press of the left button in a
/// list starts (#1243).
const RC: Seen = Seen(-16, 0, 0, None);

/// The items LVN_ITEMCHANGED told the parent of, and forget them.
fn changed(program: &mut Program) -> Vec<i32> {
    let seen = core::mem::take(&mut program.seen);
    seen.iter().filter(|s| s.0 == LVN_ITEMCHANGED as i32).map(|s| s.1).collect()
}

/// #744: LVM_SETITEMSTATE changes the item it names: selecting one
/// adds it to the selection (LVS_SINGLESEL keeps one), focusing one
/// takes the focus from the other; every item (-1) may be selected
/// but not focused. The first item focused is the selection mark.
#[test]
fn setitemstate_adds_to_the_selection_but_in_a_single_selection_list() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100)], &["a", "b", "c", "d"]);
        changed(&mut program);
        assert_eq!(set_item_state(&ctx, &mut program, list, 0, LVIS_SELECTED, LVIS_SELECTED), 1);
        assert_eq!(set_item_state(&ctx, &mut program, list, 2, LVIS_SELECTED, LVIS_SELECTED), 1);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), 2, "LVM_GETSELECTEDCOUNT");
        assert_eq!(selection(&ctx, &mut program, list), (vec![0, 2], None));
        assert_eq!(changed(&mut program), vec![0, 2], "one LVN_ITEMCHANGED each");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1042, 0, 0), u32::MAX, "no selection mark yet");
        set_item_state(&ctx, &mut program, list, 1, LVIS_FOCUSED, LVIS_FOCUSED);
        set_item_state(&ctx, &mut program, list, 3, LVIS_FOCUSED | LVIS_SELECTED, LVIS_FOCUSED | LVIS_SELECTED);
        assert_eq!(selection(&ctx, &mut program, list), (vec![0, 2, 3], Some(3)), "one focus");
        assert_eq!(changed(&mut program), vec![1, 1, 3], "item 1 focused, then not");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1042, 0, 0), 1, "the first item focused");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1043, 0, 2), 1, "LVM_SETSELECTIONMARK: the old one");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1043, 0, 9), 2, "past the items: kept");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1042, 0, 0), 2);
        // Deselecting one leaves the others.
        set_item_state(&ctx, &mut program, list, 0, 0, LVIS_SELECTED);
        assert_eq!(selection(&ctx, &mut program, list).0, vec![2, 3]);
        // Every item: selected; focused, refused.
        assert_eq!(set_item_state(&ctx, &mut program, list, u32::MAX, LVIS_SELECTED, LVIS_SELECTED), 1);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), 4);
        assert_eq!(set_item_state(&ctx, &mut program, list, u32::MAX, LVIS_FOCUSED, LVIS_FOCUSED), 0);
        assert_eq!(selection(&ctx, &mut program, list).1, Some(3));
        // The mark follows its item when one is deleted before it.
        listview_proc(&ctx, &mut program, list, 0x1008, 0, 0);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1042, 0, 0), 1);

        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_SINGLESEL);
        fill(&ctx, &mut program, list, &[("Name", 100)], &["a", "b", "c", "d"]);
        set_item_state(&ctx, &mut program, list, 0, LVIS_SELECTED, LVIS_SELECTED);
        changed(&mut program);
        set_item_state(&ctx, &mut program, list, 2, LVIS_SELECTED, LVIS_SELECTED);
        assert_eq!(selection(&ctx, &mut program, list).0, vec![2], "LVS_SINGLESEL keeps one");
        assert_eq!(changed(&mut program), vec![0, 2]);
        assert_eq!(set_item_state(&ctx, &mut program, list, u32::MAX, LVIS_SELECTED, LVIS_SELECTED), 0, "not all of them");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), 1);
    }
}

/// A press of the left button on item `index`'s label with `keys`
/// (MK_CONTROL, MK_SHIFT).
pub(super) fn press(ctx: &ApiContext, program: &mut Program, list: u32, index: usize, keys: u32) {
    let label = item_rects(ctx, program, list, index).unwrap().text;
    send(ctx, program, list, 0x0201, 1 | keys, at(label.left + 3, label.top + 3));
}

/// #743: Ctrl+click toggles an item, Shift+click selects the range
/// from the selection mark, both add it; a plain click selects one
/// item, and on one of several selected items (its button let go
/// without a drag) it ends with that one alone; a click on no item
/// deselects all. An LVS_SINGLESEL list keeps one.
#[test]
fn ctrl_and_shift_clicks_select_several_items() {
    let (ctx, mut program, list) = program_list(4, LVS_REPORT);
    fill(&ctx, &mut program, list, &[("Name", 100)], &["a", "b", "c", "d", "e"]);
    program.take();
    press(&ctx, &mut program, list, 1, 0);
    assert_eq!(selection(&ctx, &mut program, list), (vec![1], Some(1)));
    // (And NM_SETFOCUS, the list taking the focus, #2222.)
    assert_eq!(program.take().into_iter().filter(|s| s.0 != -7).collect::<Vec<_>>(), vec![RC, Seen(NM_CLICK as i32, 1, 0, None)]);
    press(&ctx, &mut program, list, 3, MK_CONTROL);
    assert_eq!(selection(&ctx, &mut program, list), (vec![1, 3], Some(3)));
    press(&ctx, &mut program, list, 1, MK_CONTROL);
    assert_eq!(selection(&ctx, &mut program, list), (vec![3], Some(1)), "Ctrl toggles it off; the focus moves");
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1042, 0, 0), 1, "the mark");
    press(&ctx, &mut program, list, 4, MK_SHIFT);
    assert_eq!(selection(&ctx, &mut program, list), (vec![1, 2, 3, 4], Some(4)), "from the mark");
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1042, 0, 0), 1, "the mark stays");
    press(&ctx, &mut program, list, 0, MK_SHIFT);
    assert_eq!(selection(&ctx, &mut program, list).0, vec![0, 1], "the range again: the rest deselected");
    press(&ctx, &mut program, list, 3, MK_CONTROL);
    press(&ctx, &mut program, list, 4, MK_CONTROL | MK_SHIFT);
    assert_eq!(selection(&ctx, &mut program, list), (vec![0, 1, 3, 4], Some(4)), "Ctrl+Shift adds the range");
    program.take();
    // A click (let go at once) on one of them: it alone.
    press(&ctx, &mut program, list, 1, 0);
    assert_eq!(selection(&ctx, &mut program, list), (vec![1], Some(1)));
    // On no item: none.
    send(&ctx, &mut program, list, 0x0201, 1, at(50, 190));
    assert_eq!(selection(&ctx, &mut program, list).0, Vec::<usize>::new());
    assert_eq!(program.take(), vec![RC, Seen(NM_CLICK as i32, 1, 0, None), RC, Seen(NM_CLICK as i32, -1, 0, None)]);

    // The icon views alike.
    listview_proc(&ctx, &mut program, list, 0x108E, LVS_SMALLICON, 0);
    for (index, keys) in [(0, 0), (2, MK_CONTROL)] {
        let rect = item_rects(&ctx, &mut program, list, index).unwrap().text;
        send(&ctx, &mut program, list, 0x0201, 1 | keys, at(rect.left + 2, rect.top + 2));
    }
    assert_eq!(selection(&ctx, &mut program, list), (vec![0, 2], Some(2)));

    let (ctx, mut program, list) = program_list(4, LVS_REPORT | LVS_SINGLESEL);
    fill(&ctx, &mut program, list, &[("Name", 100)], &["a", "b", "c"]);
    press(&ctx, &mut program, list, 0, 0);
    press(&ctx, &mut program, list, 2, MK_CONTROL);
    press(&ctx, &mut program, list, 1, MK_SHIFT);
    assert_eq!(selection(&ctx, &mut program, list), (vec![1], Some(1)), "LVS_SINGLESEL: one");
}

/// #743: the keys move the focus: an arrow selects the item alone,
/// Shift+arrow the range from the mark, Ctrl+arrow only moves the
/// focus and Ctrl+Space toggles the focused item; Space selects it.
#[test]
fn shift_and_ctrl_with_the_keys_select_several_items() {
    let (ctx, mut program, list) = program_list(4, LVS_REPORT);
    fill(&ctx, &mut program, list, &[("Name", 100)], &["a", "b", "c", "d", "e"]);
    let key = |ctx: &ApiContext, program: &mut Program, vk: u32, shift: bool, ctrl: bool| {
        ctx.shared.borrow_mut().gui.keys[0x10] = if shift { 0x80 } else { 0 };
        ctx.shared.borrow_mut().gui.keys[0x11] = if ctrl { 0x80 } else { 0 };
        send(ctx, program, list, 0x0100, vk, 0);
    };
    const DOWN: u32 = 0x28;
    const UP: u32 = 0x26;
    const SPACE: u32 = 0x20;
    key(&ctx, &mut program, DOWN, false, false);
    assert_eq!(selection(&ctx, &mut program, list), (vec![0], Some(0)));
    key(&ctx, &mut program, DOWN, false, false);
    assert_eq!(selection(&ctx, &mut program, list), (vec![1], Some(1)));
    key(&ctx, &mut program, DOWN, true, false);
    key(&ctx, &mut program, DOWN, true, false);
    assert_eq!(selection(&ctx, &mut program, list), (vec![1, 2, 3], Some(3)), "Shift: from the mark");
    key(&ctx, &mut program, UP, true, false);
    assert_eq!(selection(&ctx, &mut program, list), (vec![1, 2], Some(2)));
    key(&ctx, &mut program, DOWN, false, true);
    key(&ctx, &mut program, DOWN, false, true);
    assert_eq!(selection(&ctx, &mut program, list), (vec![1, 2], Some(4)), "Ctrl moves the focus alone");
    key(&ctx, &mut program, SPACE, false, true);
    assert_eq!(selection(&ctx, &mut program, list), (vec![1, 2, 4], Some(4)), "Ctrl+Space adds it");
    key(&ctx, &mut program, SPACE, false, true);
    assert_eq!(selection(&ctx, &mut program, list).0, vec![1, 2], "and takes it out");
    key(&ctx, &mut program, SPACE, false, false);
    assert_eq!(selection(&ctx, &mut program, list), (vec![4], Some(4)), "Space: it alone");
}

/// #741: a press on an item that moves past the drag rectangle
/// (SM_CXDRAG x SM_CYDRAG) with the button held is LVN_BEGINDRAG
/// (iItem, ptAction where it was pressed), the selection kept and no
/// NM_CLICK; one that stays in it is a click. The right button's:
/// LVN_BEGINRDRAG, or NM_RCLICK and WM_CONTEXTMENU.
#[test]
fn dragging_an_item_is_lvn_begindrag() {
    use crate::win32::RawInput;
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100)], &["a", "b", "c", "d"]);
        press(&ctx, &mut program, list, 1, 0);
        press(&ctx, &mut program, list, 3, MK_CONTROL);
        program.take();
        program.host = true;
        let label = item_rects(&ctx, &mut program, list, 1).unwrap().text;
        let (x, y) = (label.left + 3, label.top + 3);
        let (sx, sy) = {
            let shared = ctx.shared.borrow();
            let (cx, cy) = user::client_screen_origin(&shared.gui, list);
            (cx + x, cy + y)
        };
        let input = |ctx: &ApiContext, button: u8, events: &[RawInput]| {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.keys[1 + button as usize] = 0x80;
            for event in events {
                shared.gui.push_input(*event);
            }
        };
        let up = |button| RawInput::Button { x: sx + 4, y: sy, button, down: false };
        // Pressed on a selected item, dragged: the selection stays.
        input(&ctx, 0, &[RawInput::Move { x: sx + 2, y: sy }, RawInput::Move { x: sx + 4, y: sy }, up(0)]);
        send(&ctx, &mut program, list, 0x0201, 1, at(x, y));
        assert_eq!(program.take(), vec![RC, Seen(LVN_BEGINDRAG as i32, 1, 0, Some(format!("{x} {y}")))]);
        assert_eq!(selection(&ctx, &mut program, list), (vec![1, 3], Some(1)));
        assert_eq!(ctx.shared.borrow_mut().gui.input.drain(..).collect::<Vec<_>>(), vec![up(0)], "the release is the drag's");
        // Let go in the rectangle: a click; it alone.
        input(&ctx, 0, &[RawInput::Move { x: sx + 3, y: sy - 3 }, up(0)]);
        send(&ctx, &mut program, list, 0x0201, 1, at(x, y));
        assert_eq!(program.take(), vec![RC, Seen(NM_CLICK as i32, 1, 0, None)]);
        assert_eq!(selection(&ctx, &mut program, list), (vec![1], Some(1)));
        // The right button, on another item: it is selected; dragged.
        let third = item_rects(&ctx, &mut program, list, 2).unwrap().text;
        let (tx, ty) = (third.left + 3, third.top + 3);
        input(&ctx, 1, &[RawInput::Move { x: sx, y: sy + (ty - y) + 6 }]);
        send(&ctx, &mut program, list, 0x0204, 2, at(tx, ty));
        // (NM_RELEASEDCAPTURE first, as a left press's, #1526.)
        assert_eq!(program.take(), vec![RC, Seen(LVN_BEGINRDRAG as i32, 2, 0, Some(format!("{tx} {ty}")))]);
        assert_eq!(selection(&ctx, &mut program, list), (vec![2], Some(2)));
        // Let go: NM_RCLICK, then the context menu (the parent's).
        input(&ctx, 1, &[RawInput::Button { x: sx, y: sy + (ty - y), button: 1, down: false }]);
        send(&ctx, &mut program, list, 0x0204, 2, at(tx, ty));
        assert_eq!(program.take(), vec![RC, Seen(crate::win32::header::NM_RCLICK as i32, 2, 0, Some(format!("{tx} {ty}")))]);
        assert_eq!(program.context_menus, vec![(list, (sx as u32 & 0xFFFF) | ((sy + ty - y) as u32) << 16)]);
        send(&ctx, &mut program, list, 0x0205, 0, at(tx, ty));
        assert_eq!(program.context_menus.len(), 1, "WM_RBUTTONUP is no second menu");
        assert_eq!(program.waits, 0, "never waited");
    }
}

/// A key pressed with Shift and Ctrl held or not.
pub(super) fn key(ctx: &ApiContext, program: &mut Program, list: u32, vk: u32, shift: bool, ctrl: bool) {
    ctx.shared.borrow_mut().gui.keys[0x10] = if shift { 0x80 } else { 0 };
    ctx.shared.borrow_mut().gui.keys[0x11] = if ctrl { 0x80 } else { 0 };
    send(ctx, program, list, 0x0100, vk, 0);
    ctx.shared.borrow_mut().gui.keys[0x10] = 0;
    ctx.shared.borrow_mut().gui.keys[0x11] = 0;
}

/// The LVN_ITEMCHANGEDs (-101) and LVN_ODSTATECHANGEDs (-115) seen,
/// with their item (iFrom), and forget all.
fn state_changes(program: &mut Program) -> Vec<(i32, i32)> {
    core::mem::take(&mut program.seen).into_iter().filter(|s| s.0 == -101 || s.0 == -115).map(|s| (s.0, s.1)).collect()
}

/// #765: a virtual list's keys select as Windows' do (the sequences
/// of Wine's test_ownerdata_multiselect, which Windows passes): the
/// selection goes whole in one LVN_ITEMCHANGED of row -1, a range of
/// more than one row is one LVN_ODSTATECHANGED, one row an
/// LVN_ITEMCHANGED; the focus moves item by item.
#[test]
fn a_virtual_list_selects_ranges_as_windows_tells_them() {
    const DOWN: u32 = 0x28;
    const UP: u32 = 0x26;
    const IC: i32 = -101;
    const OD: i32 = -115;
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_OWNERDATA);
        listview_proc(&ctx, &mut program, list, 0x102F, 20, 0);
        assert_eq!(set_item_state(&ctx, &mut program, list, 0, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED), 1);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1043, 0, 0), 0, "LVM_SETSELECTIONMARK");
        program.seen.clear();
        let steps: [(u32, bool, bool, &[(i32, i32)], u32); 14] = [
            (DOWN, true, false, &[(IC, -1), (OD, 0), (IC, 0), (IC, 1)], 2),
            (UP, true, false, &[(IC, -1), (IC, 0), (IC, 1), (IC, 0)], 1),
            (DOWN, true, true, &[(IC, -1), (OD, 0), (IC, 0), (IC, 1)], 2),
            (UP, true, true, &[(IC, -1), (IC, 0), (IC, 1), (IC, 0)], 1),
            (DOWN, false, true, &[(IC, 0), (IC, 1)], 1),
            (DOWN, true, true, &[(IC, -1), (OD, 0), (IC, 1), (IC, 2)], 3),
            (DOWN, false, false, &[(IC, -1), (IC, 2), (IC, 3)], 1),
            (UP, true, false, &[(IC, -1), (OD, 2), (IC, 3), (IC, 2)], 2),
            (DOWN, true, false, &[(IC, -1), (IC, 3), (IC, 2), (IC, 3)], 1),
            (UP, true, true, &[(IC, -1), (OD, 2), (IC, 3), (IC, 2)], 2),
            (DOWN, true, true, &[(IC, -1), (IC, 3), (IC, 2), (IC, 3)], 1),
            (UP, false, true, &[(IC, 3), (IC, 2)], 1),
            (UP, true, true, &[(IC, -1), (OD, 1), (IC, 2), (IC, 1)], 3),
            (UP, false, false, &[(IC, -1), (IC, 1), (IC, 0)], 1),
        ];
        for (step, (vk, shift, ctrl, expected, count)) in steps.into_iter().enumerate() {
            key(&ctx, &mut program, list, vk, shift, ctrl);
            assert_eq!(state_changes(&mut program), expected, "{ptr_size}: step {step}");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), count, "{ptr_size}: step {step}: LVM_GETSELECTEDCOUNT");
        }
        // The range's notification: iFrom, iTo, uNewState LVIS_SELECTED.
        key(&ctx, &mut program, list, DOWN, true, false);
        assert_eq!(program.seen.iter().find(|s| s.0 == OD), Some(&Seen(OD, 0, 1, Some("2 0".into()))), "{ptr_size}");
    }
}

/// #765: LVM_SETITEMSTATE(-1) on a virtual list of 100 million rows:
/// selecting them all is TRUE, one LVN_ITEMCHANGED of row -1
/// (uNewState LVIS_SELECTED, uOldState 0, as Windows' in Wine's
/// test_ownerdata), again too; deselecting them is one (uOldState
/// LVIS_SELECTED), and again with none selected nothing. Shift+End
/// selects to the last row in one LVN_ODSTATECHANGED; Ctrl+Shift+click
/// adds a range without deselecting; LVM_GETNEXTITEM walks the ranges;
/// LVM_SETITEMCOUNT cuts them. No row keeps a state of its own.
#[test]
fn a_virtual_list_selects_all_of_100_million_rows() {
    const ROWS: u32 = 100_000_000;
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_OWNERDATA);
        listview_proc(&ctx, &mut program, list, 0x102F, ROWS, 0);
        program.seen.clear();
        for _ in 0..2 {
            assert_eq!(set_item_state(&ctx, &mut program, list, u32::MAX, LVIS_SELECTED, LVIS_SELECTED), 1);
            assert_eq!(core::mem::take(&mut program.seen), [Seen(-101, -1, 0, Some("2 0".into()))], "{ptr_size}");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), ROWS);
        }
        assert_eq!(selected_ranges(&ctx, list), [(0, ROWS as usize)]);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, 99_999_998, 2), 99_999_999, "LVNI_SELECTED");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, 99_999_999, 2), u32::MAX);
        assert_eq!(set_item_state(&ctx, &mut program, list, u32::MAX, 0, LVIS_SELECTED), 1);
        // (After LVN_ODCACHEHINT of the rows shown, #2357: `list_2356`.)
        program.seen.retain(|seen| seen.0 != -113);
        assert_eq!(core::mem::take(&mut program.seen), [Seen(-101, -1, 0, Some("0 2".into()))], "{ptr_size}");
        assert_eq!(set_item_state(&ctx, &mut program, list, u32::MAX, 0, LVIS_SELECTED), 1);
        assert!(program.seen.is_empty(), "{ptr_size}: nothing was selected");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), 0);
        // Row 5 clicked, then Shift+End: rows 5 to the last.
        press(&ctx, &mut program, list, 5, 0);
        program.seen.clear();
        key(&ctx, &mut program, list, 0x23, true, false);
        assert_eq!(program.seen.iter().filter(|s| s.0 == -115).cloned().collect::<Vec<_>>(), [Seen(-115, 5, ROWS as i32 - 1, Some("2 0".into()))], "{ptr_size}");
        // (Without LVN_ODCACHEHINT and the indents asked after a row's
        // change, #2357: `list_2356`.)
        program.seen.retain(|seen| seen.0 != -113 && seen.0 != -150 && seen.0 != -177);
        assert_eq!(program.seen.len(), 5, "{ptr_size}: LVN_KEYDOWN, row -1, the range and the focus moving: {:?}", program.seen);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), ROWS - 5);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 1), ROWS - 1, "LVNI_FOCUSED: the last");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1042, 0, 0), 5, "the mark stays");
        assert!(with_list(&ctx, list, |l| l.items.states().len() <= 1), "{ptr_size}: only the focus keeps a row");
        // Ctrl+Shift+click on row 1 adds rows 1..5 (from the mark).
        key(&ctx, &mut program, list, 0x24, false, true);
        program.seen.clear();
        press(&ctx, &mut program, list, 1, MK_CONTROL | MK_SHIFT);
        assert_eq!(state_changes(&mut program)[0], (-115, 1), "{ptr_size}: no deselection first");
        assert_eq!(selected_ranges(&ctx, list), [(1, ROWS as usize)]);
        // A smaller count cuts the ranges; a row deleted moves them.
        listview_proc(&ctx, &mut program, list, 0x102F, 10, 0);
        assert_eq!(selected_ranges(&ctx, list), [(1, 10)]);
        listview_proc(&ctx, &mut program, list, 0x1008, 0, 0);
        assert_eq!(selected_ranges(&ctx, list), [(0, 9)]);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x102C, 8, LVIS_SELECTED), LVIS_SELECTED);
        // A plain click (on a selected row, let go): the selection
        // goes whole (row -1), then it.
        program.seen.clear();
        press(&ctx, &mut program, list, 3, 0);
        assert!(state_changes(&mut program).contains(&(-101, -1)), "{ptr_size}");
        assert_eq!(selected_ranges(&ctx, list), [(3, 4)]);
    }
}

/// #764: a press on no item dragged past the drag rectangle is a
/// marquee (LVN_MARQUEEBEGIN first, the parent may refuse it): the
/// rows whose middle its frame reaches are selected as it moves, those
/// it leaves go back, and with Ctrl it toggles them; then, as Windows'
/// (#1541), NM_RELEASEDCAPTURE and NM_CLICK. An LVS_SINGLESEL list has
/// none: NM_CLICK at once. The frame is drawn while it lasts.
#[test]
fn a_drag_on_no_item_selects_with_a_marquee() {
    use crate::win32::RawInput;
    const MARQUEEBEGIN: i32 = -156;
    for ptr_size in [4, 8] {
        for single in [false, true] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | if single { LVS_SINGLESEL } else { 0 });
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["a", "b", "c", "d", "e"]);
            press(&ctx, &mut program, list, 0, 0);
            program.seen.clear();
            program.host = true;
            let (sx, sy) = {
                let shared = ctx.shared.borrow();
                user::client_screen_origin(&shared.gui, list)
            };
            let rect = |program: &mut Program, i: usize| item_rects(&ctx, program, list, i).unwrap().bounds;
            let (r1, r3) = (rect(&mut program, 1), rect(&mut program, 3));
            let drag = |ctx: &ApiContext, program: &mut Program, from: (i32, i32), moves: &[(i32, i32)], keys: u32| {
                {
                    let mut shared = ctx.shared.borrow_mut();
                    shared.gui.keys[1] = 0x80;
                    shared.gui.keys[0x11] = if keys & MK_CONTROL != 0 { 0x80 } else { 0 };
                    for &(x, y) in moves {
                        shared.gui.push_input(RawInput::Move { x: sx + x, y: sy + y });
                    }
                    let last = moves.last().copied().unwrap_or(from);
                    shared.gui.push_input(RawInput::Button { x: sx + last.0, y: sy + last.1, button: 0, down: false });
                }
                send(ctx, program, list, 0x0201, 1 | keys, at(from.0, from.1));
                ctx.shared.borrow_mut().gui.keys[0x11] = 0;
            };
            // From under the rows up into row 1: rows 1 to 4.
            // (From x 3 to 12: the middle of the labels "a" to "e".)
            drag(&ctx, &mut program, (3, 190), &[(3, 180), (12, r1.top + 3)], 0);
            if single {
                assert_eq!(program.take(), vec![RC, Seen(NM_CLICK as i32, -1, 0, None)], "{ptr_size}: no marquee in an LVS_SINGLESEL list");
                assert_eq!(selection(&ctx, &mut program, list).0, Vec::<usize>::new());
                continue;
            }
            assert_eq!(program.take(), vec![RC, Seen(MARQUEEBEGIN, 0, 0, None), RC, Seen(NM_CLICK as i32, -1, 0, None)], "{ptr_size}: NM_CLICK after it");
            assert_eq!(selection(&ctx, &mut program, list).0, vec![1, 2, 3, 4], "{ptr_size}");
            assert_eq!(with_list(&ctx, list, |l| l.marquee), None, "the frame goes with the button");
            // Back down to row 3: rows 1 and 2 go back.
            drag(&ctx, &mut program, (3, 190), &[(3, 180), (12, r1.top + 3), (12, r3.top + 3)], 0);
            assert_eq!(selection(&ctx, &mut program, list).0, vec![3, 4], "{ptr_size}");
            // Ctrl: toggled (3 and 4 were selected); nothing deselected first.
            drag(&ctx, &mut program, (3, 190), &[(3, 180), (12, r1.top + 3)], MK_CONTROL);
            assert_eq!(selection(&ctx, &mut program, list).0, vec![1, 2], "{ptr_size}");
            // Right of the columns: nothing touched.
            drag(&ctx, &mut program, (200, 190), &[(200, 180), (220, r1.top + 3)], 0);
            assert_eq!(selection(&ctx, &mut program, list).0, Vec::<usize>::new(), "{ptr_size}");
            // The parent refuses it.
            program.answers.insert(MARQUEEBEGIN, 1);
            drag(&ctx, &mut program, (3, 190), &[(3, 180), (12, r1.top + 3)], 0);
            assert_eq!(selection(&ctx, &mut program, list).0, Vec::<usize>::new(), "{ptr_size}");
            program.answers.clear();
            // (The moves after it are the program's messages.)
            assert_eq!(ctx.shared.borrow_mut().gui.input.drain(..).count(), 2);
            // Pressed and let go there: a click on no item.
            program.take();
            drag(&ctx, &mut program, (50, 190), &[(51, 191)], 0);
            assert_eq!(program.take(), vec![RC, Seen(NM_CLICK as i32, -1, 0, None)], "{ptr_size}");
            assert_eq!(program.waits, 0, "never waited");
            // (#844: iSubItem is the column clicked, with no item
            // too; -1 past the last column.)
            assert_eq!((click_subitem(Some(Some(1)), false), click_subitem(Some(None), false), click_subitem(None, false)), (1, -1, 0));
            // (#1526: version 6's past the last column 0.)
            assert_eq!((click_subitem(Some(Some(1)), true), click_subitem(Some(None), true), click_subitem(None, true)), (1, 0, 0));

            // The small icons: the cells the frame overlaps.
            listview_proc(&ctx, &mut program, list, 0x108E, LVS_SMALLICON, 0);
            let (c1, c2) = (rect(&mut program, 1), rect(&mut program, 2));
            // (A list made in report view measures its column as it
            // comes to small icons, #1205: the widest label and 12,
            // all five in a row of 300. From past the row's last cell
            // back along the row.)
            let cell = listview_proc(&ctx, &mut program, list, 0x1033, 1, 0) as i32 & 0xFFFF;
            assert!(cell < 60, "{cell}");
            assert_eq!((c1.top, c2.top, c1.left, c2.left), (0, 0, cell, 2 * cell));
            drag(&ctx, &mut program, (290, 8), &[(289, 8), (c1.left + 2, c1.top + 2)], 0);
            assert_eq!(selection(&ctx, &mut program, list).0, vec![1, 2, 3, 4], "{ptr_size}: small icons");
        }
    }
}

/// #776: in report view without LVS_EX_FULLROWSELECT only an item's
/// image and label's text are it: a press right of the label or in
/// another column is on no item (the selection goes, NM_CLICK of -1,
/// with Ctrl it stays), and dragged it is a marquee, not
/// LVN_BEGINDRAG. LVM_HITTEST says LVHT_NOWHERE there. With
/// LVS_EX_FULLROWSELECT, or an LVS_OWNERDRAWFIXED list, the row is
/// the item.
#[test]
fn a_press_right_of_a_report_label_is_on_no_item() {
    use crate::win32::RawInput;
    const MARQUEEBEGIN: i32 = -156;
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["a", "b", "c", "d"]);
        let rects = item_rects(&ctx, &mut program, list, 1).unwrap();
        let (right, y) = (rects.text.right + 10, rects.text.top + 3);
        assert!(right < 100, "{rects:?}: in the first column");
        let in_size = 130;
        // (A miss's subitem is the column there, #1260.)
        assert_eq!(hit_test(&ctx, &mut program, list, right, y, false), (-1, 0, LVHT_NOWHERE));
        assert_eq!(hit_test(&ctx, &mut program, list, rects.text.left + 1, y, false), (1, 0, LVHT_ONITEMLABEL));
        press(&ctx, &mut program, list, 1, 0);
        press(&ctx, &mut program, list, 2, MK_CONTROL);
        program.take();
        // Right of the label, and in the next column: no item.
        send(&ctx, &mut program, list, 0x0201, 1 | MK_CONTROL, at(right, y));
        assert_eq!(selection(&ctx, &mut program, list).0, vec![1, 2], "{ptr_size}: Ctrl keeps it");
        send(&ctx, &mut program, list, 0x0201, 1, at(in_size, y));
        assert_eq!(selection(&ctx, &mut program, list).0, Vec::<usize>::new(), "{ptr_size}");
        // (#844: iSubItem is the column clicked all the same, as
        // Windows' "item -1, subitem 1" there, run 50333635996.)
        assert_eq!(program.take(), vec![RC, Seen(NM_CLICK as i32, -1, 0, None), RC, Seen(NM_CLICK as i32, -1, 1, None)], "{ptr_size}");
        // The right button too: NM_RCLICK of no item.
        program.host = true;
        ctx.shared.borrow_mut().gui.push_input(RawInput::Button { x: 0, y: 0, button: 1, down: false });
        ctx.shared.borrow_mut().gui.keys[2] = 0x80;
        send(&ctx, &mut program, list, 0x0204, 2, at(right, y));
        ctx.shared.borrow_mut().gui.keys[2] = 0;
        // (After NM_RELEASEDCAPTURE, #1526: lv1526 "r Pm".)
        assert_eq!(program.take().iter().take(2).map(|s| (s.0, s.1)).collect::<Vec<_>>(), [(RC.0, 0), (crate::win32::header::NM_RCLICK as i32, -1)], "{ptr_size}");
        // Dragged from right of row 1's label down into row 3, back over
        // the labels: a marquee of rows 1 to 3.
        let (sx, sy) = user::client_screen_origin(&ctx.shared.borrow().gui, list);
        let r3 = item_rects(&ctx, &mut program, list, 3).unwrap().bounds;
        let back = rects.text.left + 1;
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.keys[1] = 0x80;
            shared.gui.push_input(RawInput::Move { x: sx + right, y: sy + y + 6 });
            shared.gui.push_input(RawInput::Move { x: sx + back, y: sy + r3.top + 3 });
            shared.gui.push_input(RawInput::Button { x: sx + back, y: sy + r3.top + 3, button: 0, down: false });
        }
        send(&ctx, &mut program, list, 0x0201, 1, at(right, y));
        ctx.shared.borrow_mut().gui.keys[1] = 0;
        assert_eq!(program.take().iter().map(|s| s.0).collect::<Vec<_>>(), vec![-16, MARQUEEBEGIN, -16, NM_CLICK as i32], "{ptr_size}: no LVN_BEGINDRAG");
        assert_eq!(selection(&ctx, &mut program, list).0, vec![1, 2, 3], "{ptr_size}");
        program.host = false;

        // LVS_EX_FULLROWSELECT: the row is the item, LVHT_ONITEM in
        // version 5 off its parts (#1249: lv1249 "Vreport O O w1",
        // "43:0/e" to the client's end).
        listview_proc(&ctx, &mut program, list, 0x1036, LVS_EX_FULLROWSELECT, LVS_EX_FULLROWSELECT);
        assert_eq!(hit_test(&ctx, &mut program, list, in_size, y, false), (1, 1, 0xE));
        send(&ctx, &mut program, list, 0x0201, 1, at(in_size, y));
        assert_eq!(selection(&ctx, &mut program, list), (vec![1], Some(1)), "{ptr_size}: full row");
        listview_proc(&ctx, &mut program, list, 0x1036, LVS_EX_FULLROWSELECT, 0);

        // LVS_OWNERDRAWFIXED alike.
        ctx.shared.borrow_mut().gui.window_mut(list).unwrap().style |= LVS_OWNERDRAWFIXED;
        assert_eq!(hit_test(&ctx, &mut program, list, right, y, false).0, 1);
        let y2 = item_rects(&ctx, &mut program, list, 2).unwrap().text.top + 3;
        send(&ctx, &mut program, list, 0x0201, 1, at(right, y2));
        assert_eq!(selection(&ctx, &mut program, list), (vec![2], Some(2)), "{ptr_size}: owner-drawn rows");
    }
}

/// #764: the marquee's frame is drawn dotted over the list while it
/// is dragged.
#[test]
fn the_marquee_is_drawn() {
    let (ctx, mut program, list) = program_list(4, LVS_REPORT);
    fill(&ctx, &mut program, list, &[("Name", 100)], &["a"]);
    with_list(&ctx, list, |l| l.marquee = Some(crate::win32::gfx::Rect::new(10, 40, 60, 90)));
    listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
    let pixel = |x: i32, y: i32| list_pixel(&ctx, list, x, y);
    assert_eq!(pixel(10, 40), 0, "a dot at the corner");
    assert_ne!(pixel(11, 40), 0, "then a gap");
    assert_eq!(pixel(12, 40), 0);
    assert_eq!(pixel(60, 90), 0, "the far corner");
    assert_ne!(pixel(30, 60), 0, "not inside");
    with_list(&ctx, list, |l| l.marquee = None);
    listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
    assert_ne!(pixel(10, 40), 0, "gone with it");
}

/// #764: Shift in the icon views selects the rectangle of items from
/// the mark (Wine's SetGroupSelection); the arrows go through the
/// grid, PgDn and PgUp a screenful; LVM_GETNEXTITEM's directions
/// follow the grid too.
#[test]
fn icon_views_select_rectangles_and_move_through_their_grid() {
    const RIGHT: u32 = 0x27;
    const DOWN: u32 = 0x28;
    const LEFT: u32 = 0x25;
    let (ctx, mut program, list) = program_list(4, LVS_ICON);
    let labels: Vec<String> = (0..10).map(|i| format!("{i}")).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    // LVM_SETICONSPACING: cells of 75 x 56 (43 x 43 with no images).
    listview_proc(&ctx, &mut program, list, 0x1035, 0, 75 | 56 << 16);
    fill(&ctx, &mut program, list, &[], &labels);
    let grid = grid_of(&ctx, &mut program, list);
    assert_eq!((grid.per_row, grid.per_column), (4, 3), "75 x 56 cells in 300 x 200");
    let click = |ctx: &ApiContext, program: &mut Program, index: usize, keys: u32| {
        let rect = item_rects(ctx, program, list, index).unwrap().icon;
        send(ctx, program, list, 0x0201, 1 | keys, at(rect.left + 2, rect.top + 2));
    };
    click(&ctx, &mut program, 1, 0);
    click(&ctx, &mut program, 6, MK_SHIFT);
    assert_eq!(selection(&ctx, &mut program, list), (vec![1, 2, 5, 6], Some(6)), "the rectangle 1..6");
    click(&ctx, &mut program, 8, MK_SHIFT);
    assert_eq!(selection(&ctx, &mut program, list).0, vec![0, 1, 4, 5, 8, 9], "from the mark (1) to 8");
    // Shift+Right from 8: the rectangle 1..9.
    key(&ctx, &mut program, list, RIGHT, true, false);
    assert_eq!(selection(&ctx, &mut program, list), (vec![1, 5, 9], Some(9)));
    // The arrows: a row of the grid down, an item along it.
    key(&ctx, &mut program, list, LEFT, false, false);
    assert_eq!(selection(&ctx, &mut program, list), (vec![8], Some(8)));
    key(&ctx, &mut program, list, LEFT, false, false);
    assert_eq!(selection(&ctx, &mut program, list).1, Some(8), "the row starts");
    key(&ctx, &mut program, list, 0x26, false, false);
    assert_eq!(selection(&ctx, &mut program, list), (vec![4], Some(4)));
    key(&ctx, &mut program, list, DOWN, false, false);
    key(&ctx, &mut program, list, DOWN, false, false);
    assert_eq!(selection(&ctx, &mut program, list).1, Some(8), "no item below");
    key(&ctx, &mut program, list, 0x21, false, false);
    assert_eq!(selection(&ctx, &mut program, list).1, Some(0), "PgUp: a screenful back");
    key(&ctx, &mut program, list, 0x22, false, false);
    // (Three whole rows of 56 under item 0 is no item's place: the
    // nearest is item 8, in its column, #2326.)
    assert_eq!(selection(&ctx, &mut program, list).1, Some(8), "PgDn: the item nearest a page under");
    key(&ctx, &mut program, list, RIGHT, false, false);
    assert_eq!(selection(&ctx, &mut program, list), (vec![9], Some(9)));
    // LVM_GETNEXTITEM: LVNI_BELOW, LVNI_TORIGHT, LVNI_ABOVE, LVNI_TOLEFT.
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, 1, 0x200), 5);
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, 1, 0x800), 2);
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, 3, 0x800), u32::MAX);
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, 5, 0x100), 1);
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, 5, 0x400), 4);
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, 1, 0x200 | 2), 9, "below and selected");
    // The list view: Right goes a column.
    let (ctx, mut program, list) = program_list(4, LVS_LIST);
    let labels: Vec<String> = (0..40).map(|i| format!("{i}")).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    fill(&ctx, &mut program, list, &[], &labels);
    let per_column = grid_of(&ctx, &mut program, list).per_column;
    key(&ctx, &mut program, list, 0x24, false, false);
    key(&ctx, &mut program, list, RIGHT, false, false);
    assert_eq!(selection(&ctx, &mut program, list).1, Some(per_column), "a column on");
}

/// #764: PgDn and PgUp in the report view: to the bottom (top) row
/// shown, then a page on, scrolling; Shift selects the page.
#[test]
fn page_keys_page_the_report_view() {
    let (ctx, mut program, list) = program_list(4, LVS_REPORT);
    let labels: Vec<String> = (0..40).map(|i| format!("{i}")).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    fill(&ctx, &mut program, list, &[("Name", 100)], &labels);
    let page = visible_rows(&ctx, list);
    assert!(page > 3 && page < 20, "{page}");
    key(&ctx, &mut program, list, 0x24, false, false);
    key(&ctx, &mut program, list, 0x22, false, false);
    assert_eq!(selection(&ctx, &mut program, list), (vec![page - 1], Some(page - 1)), "the bottom row shown");
    key(&ctx, &mut program, list, 0x22, false, false);
    assert_eq!(selection(&ctx, &mut program, list).1, Some(2 * page - 2), "a page on");
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1027, 0, 0) as usize, page - 1, "scrolled to it");
    key(&ctx, &mut program, list, 0x21, false, false);
    assert_eq!(selection(&ctx, &mut program, list).1, Some(page - 1), "PgUp: the top row shown");
    key(&ctx, &mut program, list, 0x22, true, false);
    assert_eq!(selection(&ctx, &mut program, list).0, (page - 1..=2 * page - 2).collect::<Vec<_>>(), "Shift: the page selected");
    for _ in 0..10 {
        key(&ctx, &mut program, list, 0x22, false, false);
    }
    assert_eq!(selection(&ctx, &mut program, list).1, Some(39), "never past the last");
    // Left and Right move nothing in the report view.
    key(&ctx, &mut program, list, 0x25, false, false);
    assert_eq!(selection(&ctx, &mut program, list), (vec![39], Some(39)));
}

/// #532: NMLISTVIEW's iItem follows its 24-byte NMHDR in a 64-bit
/// process (it was read 4 bytes early).
#[test]
fn nmlistview_is_laid_out_as_windows_does() {
    use crate::win32::x64::NMLISTVIEW;
    assert_eq!((NMLISTVIEW.size(false), NMLISTVIEW.size(true)), (44, 64));
    let memory = crate::win32::nt6::testing::Sparse::new(8);
    let view = crate::win32::x64::View::new(&memory, &NMLISTVIEW, 0);
    assert_eq!((view.at(4), view.at(5), view.at(11)), (24, 28, 56));
    let memory = crate::win32::nt6::testing::Sparse::new(4);
    let view = crate::win32::x64::View::new(&memory, &NMLISTVIEW, 0);
    assert_eq!((view.at(4), view.at(5), view.at(11)), (12, 16, 40));
}
