//! A list view's item state changes, each asked of the parent first
//! (LVN_ITEMCHANGING, a nonzero answer refuses it) and then told
//! (LVN_ITEMCHANGED), in the order Windows' list makes them for clicks,
//! keys and messages (#1243; `scripts/windows-oracle/lv1066.c` rounds
//! lv1237, lv1243 and lv1243b, both comctl32 versions).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Item `index`'s state bits under `mask` set to `state`'s: the parent
/// asked first (LVN_ITEMCHANGING, uNewState and uOldState the states
/// under the mask), even when nothing would change (a click on a selected
/// and focused item is "new 3 old 3"; LVM_SETITEMSTATE of a mask of 0
/// "new 0 old 0"), then, unless it refused, the bits set and the parent
/// told when they changed (LVN_ITEMCHANGED). An LVS_OWNERDATA list asks
/// nothing, as Windows' (lv1243: not even with a parent refusing all).
/// False when refused (or the list is gone).
pub(super) fn change_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, state: u32, mask: u32) -> bool {
    if !ask_change(ctx, memory, hwnd, index, state, mask) {
        return false;
    }
    apply_change(ctx, memory, hwnd, index, state, mask, true);
    true
}

/// LVN_ITEMCHANGING of `change_item` (none for a virtual list): whether
/// the change may be made.
fn ask_change(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, state: u32, mask: u32) -> bool {
    let Some((old, virtual_list)) = with_list(ctx, hwnd, |list| list.items.state(index).map(|s| (s, list.items.is_virtual()))) else { return false };
    if virtual_list {
        return true;
    }
    notify_list(ctx, memory, hwnd, LVN_ITEMCHANGING, index as i32, 0, state & mask, old & mask) == 0 && is_window(ctx, hwnd)
}

/// The bits set, and LVN_ITEMCHANGED when they changed; `indent`: a
/// report that asks its parent for its items then asks the item's
/// indent (`indent_after_change`).
fn apply_change(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, state: u32, mask: u32, indent: bool) {
    let changed = with_list(ctx, hwnd, |list| {
        let old = list.items.state(index)?;
        let new = (old & !mask) | (state & mask);
        // (The parent is told the states under the mask, as Windows'
        // uNewState and uOldState: a selected item's check box toggled
        // is "new 2000 old 1000", #1237.)
        (new != old).then(|| {
            list.items.set_state(index, new);
            (new & mask, old & mask)
        })
    });
    if let Some((new, old)) = changed {
        list_notify(ctx, memory, hwnd, LVN_ITEMCHANGED, index as i32, new, old);
        if indent {
            indent_after_change(ctx, memory, hwnd, index);
        }
        invalidate_control(ctx, hwnd);
    }
}

/// Change rows' state bits, each by `change_item`, in order: (row,
/// state, mask). A refusal leaves that row and goes on.
pub(super) fn set_states(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, wanted: &[(usize, u32, u32)]) {
    for &(index, state, mask) in wanted {
        change_item(ctx, memory, hwnd, index, state, mask);
    }
    invalidate_control(ctx, hwnd);
}

/// The rows other than `keep` with any of the `bits`, those bits cleared
/// (a virtual list's selection is in ranges: `clear_selection`).
pub(super) fn others_cleared(list: &ListView, keep: impl Fn(usize) -> bool, bits: u32) -> Vec<(usize, u32, u32)> {
    let bits = if list.items.is_virtual() { bits & !LVIS_SELECTED } else { bits };
    list.items.states().into_iter().filter(|&(i, s)| !keep(i) && s & bits != 0).map(|(i, _)| (i, 0, bits)).collect()
}

pub(super) fn single_selection(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & LVS_SINGLESEL != 0)
}

fn focused_item(ctx: &ApiContext, hwnd: u32) -> Option<usize> {
    with_list(ctx, hwnd, |list| list.items.next(0, LVIS_FOCUSED))
}

fn is_selected(ctx: &ApiContext, hwnd: u32, index: usize) -> bool {
    with_list(ctx, hwnd, |list| list.items.state(index).unwrap_or(0) & LVIS_SELECTED != 0)
}

/// The selection taken from the rows but `keep`. A virtual list's goes
/// whole, `keep` included, in one LVN_ITEMCHANGED of row -1 (none when
/// nothing was selected), as Windows' (Wine's test_ownerdata_multiselect,
/// #765). Another list's as Windows' (lv1243): the focused item's first,
/// then each selected row's from the first (the focused one again when
/// the parent refused it: "2 0/2 refused, 1 0/2 refused, 2 0/2 refused").
pub(super) fn clear_selection(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, keep: impl Fn(usize) -> bool) {
    let cleared = with_list(ctx, hwnd, |list| match list.items.selection_mut() {
        Some((selected, _)) => {
            let any = !selected.is_empty();
            selected.clear();
            Some(any)
        }
        None => None,
    });
    match cleared {
        Some(true) => {
            // (After LVN_ODCACHEHINT of the rows a report shows, #2357;
            // lv2356.c "outside", both versions.)
            hint_shown_rows(ctx, memory, hwnd);
            list_notify(ctx, memory, hwnd, LVN_ITEMCHANGED, -1, 0, LVIS_SELECTED);
            invalidate_control(ctx, hwnd);
        }
        Some(false) => {}
        None => {
            if let Some(focused) = focused_item(ctx, hwnd).filter(|&f| !keep(f) && is_selected(ctx, hwnd, f)) {
                change_item(ctx, memory, hwnd, focused, 0, LVIS_SELECTED);
            }
            let wanted = with_list(ctx, hwnd, |list| others_cleared(list, keep, LVIS_SELECTED));
            set_states(ctx, memory, hwnd, &wanted);
        }
    }
}

/// The focus moved to item `index` (a Ctrl+click, Ctrl or Shift with an
/// arrow): taken from the item that had it first (LVN_ITEMCHANGING of
/// LVIS_FOCUSED, "new 0 old 1"), then given ("new 1 old 0"). False when
/// the parent refused to take it.
pub(super) fn move_focus(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, mask: u32) -> bool {
    if let Some(focused) = focused_item(ctx, hwnd).filter(|&f| f != index) {
        if !change_item(ctx, memory, hwnd, focused, 0, LVIS_FOCUSED) {
            return false;
        }
    }
    change_item(ctx, memory, hwnd, index, mask, mask)
}

/// LVM_SETITEMSTATE and LVM_SETITEM's state of one item. Only that item
/// changes, as on Windows (#744): selecting it adds it to the selection,
/// but for an LVS_SINGLESEL list's; focusing it takes the focus from the
/// item that had it (one item has the focus), and the first item focused
/// is the selection mark when there is none. The parent is asked of the
/// item first, and the other item's focus is taken between that and the
/// item's LVN_ITEMCHANGED (lv1243: "1 1/0" asked, "0 0/1" asked and
/// told, "1 1/0" told). False when the parent refused it (LVM_SETITEMSTATE
/// then answers FALSE, lv1243 "r R1 s1=3/3").
pub(super) fn set_state(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, state: u32, mask: u32) -> bool {
    let single = single_selection(ctx, hwnd);
    let Some(virtual_list) = with_list(ctx, hwnd, |list| list.items.state(index).map(|_| list.items.is_virtual())) else { return false };
    // A list that asks its parent for its items keeps no state image:
    // setting one changes and tells nothing (#2356; lv2356.c "virtual",
    // "LVM_SETITEMSTATE 1 state 1000 mask f000": "-> 1" alone, and
    // LVM_GETITEMSTATE answers 2 after).
    let mask = if virtual_list { mask & !LVIS_STATEIMAGEMASK } else { mask };
    let set = state & mask;
    let clear = (if set & LVIS_SELECTED != 0 && single { LVIS_SELECTED } else { 0 }) | (set & LVIS_FOCUSED);
    if virtual_list {
        if mask == 0 {
            return true;
        }
        // A virtual list's selection goes whole (#765).
        if clear & LVIS_SELECTED != 0 {
            clear_selection(ctx, memory, hwnd, |i| i == index);
        }
        let wanted = with_list(ctx, hwnd, |list| {
            if set & LVIS_FOCUSED != 0 && list.mark.is_none() && list.items.next(0, LVIS_FOCUSED).is_none() {
                list.mark = Some(index);
            }
            let mut wanted = if clear != 0 { others_cleared(list, |i| i == index, clear) } else { Vec::new() };
            wanted.push((index, state, mask));
            wanted
        });
        // (The item's indent is asked after its LVN_ITEMCHANGED, not
        // that of the item the focus is taken from: lv2356.c "outside",
        // "LVM_SETITEMSTATE 4 state 3 mask 3": "item 3 ... new 0 old 1",
        // "item 4 ... new 3 old 0", "item 4 sub 0 mask 10 max -1".)
        for &(row, state, mask) in &wanted {
            apply_change(ctx, memory, hwnd, row, state, mask, row == index);
        }
        invalidate_control(ctx, hwnd);
        return true;
    }
    if !ask_change(ctx, memory, hwnd, index, state, mask) {
        return false;
    }
    let others = with_list(ctx, hwnd, |list| {
        if set & LVIS_FOCUSED != 0 && list.mark.is_none() && list.items.next(0, LVIS_FOCUSED).is_none() {
            list.mark = Some(index);
        }
        if clear != 0 { others_cleared(list, |i| i == index, clear) } else { Vec::new() }
    });
    set_states(ctx, memory, hwnd, &others);
    apply_change(ctx, memory, hwnd, index, state, mask, false);
    invalidate_control(ctx, hwnd);
    true
}

/// LVM_SETITEMSTATE of every item (-1) of a list that is not virtual, as
/// Windows' (lv1243): a deselection (the mask LVIS_SELECTED alone) asks
/// and tells of the selected items, from the first (none: nothing sent);
/// anything else of every item in turn, asked even where nothing changes.
pub(super) fn set_all_states(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, state: u32, mask: u32) {
    let wanted: Vec<_> = with_list(ctx, hwnd, |list| {
        if mask == LVIS_SELECTED && state & LVIS_SELECTED == 0 {
            list.items.states().into_iter().filter(|&(_, s)| s & LVIS_SELECTED != 0).map(|(i, _)| (i, state, mask)).collect()
        } else {
            (0..list.items.len()).map(|i| (i, state, mask)).collect()
        }
    });
    set_states(ctx, memory, hwnd, &wanted);
}

/// The state image index after `index` in a state list of `count`
/// images: the next, the first (1) past the last; 0 (none) is followed
/// by 1. Check boxes go 1, 2, 1; a program's list of three 1, 2, 3, 1
/// (#1237, lv1066.c round lv1237).
pub(super) fn next_check(index: u32, count: u32) -> u32 {
    if index + 1 > count.max(1) { 1 } else { index + 1 }
}

/// LVS_EX_CHECKBOXES: item `index`'s check box toggled, by a click on
/// its state image or by Space, as Windows' list (#1237): its state image
/// index the next (`next_check`) of the state list's, the parent asked
/// first (LVN_ITEMCHANGING, uChanged LVIF_STATE; a nonzero answer leaves
/// it) and then told (LVN_ITEMCHANGED). The selection and the focus stay.
pub(super) fn toggle_check(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) {
    let Some((old, states)) = with_list(ctx, hwnd, |list| list.items.state(index).map(|state| (state, list.images[2]))) else { return };
    let count = {
        let shared = ctx.shared.borrow();
        let lists = shared.ext.find::<crate::win32::commctrl::ImageLists>();
        lists.and_then(|lists| lists.get(&states)).map_or(2, |list| list.images.len() as u32)
    };
    // The state image it has is the parent's under a callback mask
    // (#2356; lv2356.c "mask", check boxes with a mask of f000: a click
    // on the box of an item the list keeps unchecked and the parent says
    // is checked asks "mask 8 max -1 statemask f000" and then
    // "LVN_ITEMCHANGING ... new 1000 old 1000", no LVN_ITEMCHANGED).
    let old = merged(old, item_state(ctx, memory, hwnd, index, LVIS_STATEIMAGEMASK), LVIS_STATEIMAGEMASK);
    let next = next_check((old & LVIS_STATEIMAGEMASK) >> 12, count) << 12;
    change_item(ctx, memory, hwnd, index, next, LVIS_STATEIMAGEMASK);
}

/// Item `index` selected and focused alone, the selection mark (a click,
/// an arrow key without Shift or Ctrl), as Windows' (lv1243): every item
/// deselected (`clear_selection`, `index` too), the focus taken from the
/// item that had it (refused: no more), then `index` selected and focused
/// at once ("new 3 old 0"). An LVS_SINGLESEL list's focus is taken
/// first, then its selection ("2 0/1", "2 0/2", "0 3/0").
pub(super) fn set_selection(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) {
    let Some(virtual_list) = with_list(ctx, hwnd, |list| list.items.state(index).map(|_| list.items.is_virtual())) else { return };
    if virtual_list {
        // (A key, a click: LVN_ODCACHEHINT twice before the deselection
        // is told, #2357; lv2356.c "outside", with an item selected,
        // both versions. Without one it was not measured: none here.)
        if with_list(ctx, hwnd, |list| list.items.selected_count() > 0) {
            hint_shown_rows(ctx, memory, hwnd);
        }
        clear_selection(ctx, memory, hwnd, |i| i == index);
        let wanted = with_list(ctx, hwnd, |list| {
            list.mark = Some(index);
            let mut wanted = others_cleared(list, |i| i == index, LVIS_SELECTED | LVIS_FOCUSED);
            wanted.push((index, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED));
            wanted
        });
        set_states(ctx, memory, hwnd, &wanted);
        return;
    }
    with_list(ctx, hwnd, |list| list.mark = Some(index));
    let single = single_selection(ctx, hwnd);
    if !single {
        clear_selection(ctx, memory, hwnd, |_| false);
    }
    if let Some(focused) = focused_item(ctx, hwnd).filter(|&f| f != index) {
        if !change_item(ctx, memory, hwnd, focused, 0, LVIS_FOCUSED) {
            return;
        }
    }
    if single {
        clear_selection(ctx, memory, hwnd, |_| false);
    }
    change_item(ctx, memory, hwnd, index, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
}

/// Every item deselected (a click on no item).
pub(super) fn deselect_all(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    clear_selection(ctx, memory, hwnd, |_| false);
}

/// The selection taken by a press on no item: as `deselect_all`, but the
/// focused item is asked even when it is not selected (#1526; lv1066.c
/// round lv1526, run 51253222556, both versions: a double click there,
/// item 3 focused and deselected by its first click, asks "3 0/0" before
/// NM_DBLCLK).
pub(super) fn deselect_for_press(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if let Some(focused) = focused_item(ctx, hwnd).filter(|&f| !is_selected(ctx, hwnd, f)) {
        if !with_list(ctx, hwnd, |list| list.items.is_virtual()) {
            ask_change(ctx, memory, hwnd, focused, 0, LVIS_SELECTED);
        }
    }
    deselect_all(ctx, memory, hwnd);
}

/// Rows `runs` (half-open ranges, in order) selected. A virtual list
/// keeps them as ranges and tells its parent once, LVN_ODSTATECHANGED
/// from the first row to the last, as Windows does for more than one row
/// (one row: LVN_ITEMCHANGED, #765); another list row by row.
fn select_runs(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, runs: &[(usize, usize)]) {
    let (Some(&(first, _)), Some(&(_, end))) = (runs.first(), runs.last()) else { return };
    with_list(ctx, hwnd, |list| {
        if let Some((selected, count)) = list.items.selection_mut() {
            if end - first > 1 {
                for &(start, stop) in runs {
                    selected.add(start, stop.min(count));
                }
            }
        }
    });
    if end - first > 1 && with_list(ctx, hwnd, |list| list.items.is_virtual()) {
        notify_od_state(ctx, memory, hwnd, (first, end - 1), LVIS_SELECTED, 0);
        invalidate_control(ctx, hwnd);
        return;
    }
    let wanted: Vec<_> = runs.iter().flat_map(|&(start, stop)| start..stop).map(|i| (i, LVIS_SELECTED, LVIS_SELECTED)).collect();
    set_states(ctx, memory, hwnd, &wanted);
}

/// The items Shift selects from the selection mark `mark` to `index`:
/// those between them in the report and list views, and in every view of
/// comctl32 version 6; in version 5's icon views those whose place is in
/// the rectangle the two items' cells span (#764, Wine's
/// LISTVIEW_SetGroupSelection). (#1058; Windows, lv1058.c, run
/// 50529942212: in rows of two, mark 1 and Shift+End or Shift+click on
/// the last of six selects 1 3 5 in version 5, 1 to 5 in version 6.)
/// Half-open runs, in order.
fn group_runs(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, mark: usize, index: usize) -> Vec<(usize, usize)> {
    let view = view_of(ctx, hwnd);
    let count = with_list(ctx, hwnd, |list| list.items.len());
    let (low, high) = (mark.min(index), mark.max(index).min(count.saturating_sub(1)));
    let version_6 = ctx.shared.borrow().uxtheme.themed;
    if view == LVS_REPORT || view == LVS_LIST || version_6 || low > high {
        return vec![(low, high + 1)];
    }
    let grid = grid_of(ctx, memory, hwnd);
    crate::win32::listselect::rectangle_runs(grid.per_row, count, mark, index)
}

/// How Shift selects a range, as Windows' (lv1243).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Range {
    /// A Shift+click: then `index` is selected and focused ("new 3 old
    /// 2").
    Click,
    /// Ctrl+Shift+click: the range added to the selection, nothing taken
    /// from it; then `index` selected and focused and asked to be
    /// focused once more ("0 3/2", "0 1/1").
    AddClick,
    /// Shift with a key: then the focus moved alone ("new 1 old 0").
    Key,
}

/// Shift with a click or a key: the items from the selection mark to
/// `index` selected (the mark is `index` without one), as Windows'
/// (lv1243): in the report and list views the selected items out of the
/// range deselected (`clear_selection`), then each item of the range
/// asked in turn, even those selected already ("2 2/2"); in the icon
/// views every item asked in turn, LVIS_SELECTED set in the range and
/// cleared out of it ("0 0/0" where nothing changes). Then the focus
/// taken from the item that had it and given to `index`.
pub(super) fn select_range(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, how: Range) {
    let Some(mark) = with_list(ctx, hwnd, |list| list.items.state(index).map(|_| *list.mark.get_or_insert(index))) else { return };
    let runs = group_runs(ctx, memory, hwnd, mark, index);
    let in_range = |i: usize| runs.iter().any(|&(s, e)| (s..e).contains(&i));
    let (virtual_list, count) = with_list(ctx, hwnd, |list| (list.items.is_virtual(), list.items.len()));
    let linear = matches!(view_of(ctx, hwnd), LVS_REPORT | LVS_LIST);
    if virtual_list {
        // (A virtual list's: the selection whole, then the range at once,
        // #765.)
        if how != Range::AddClick {
            clear_selection(ctx, memory, hwnd, in_range);
        }
        select_runs(ctx, memory, hwnd, &runs);
    } else if how == Range::AddClick || linear {
        if how != Range::AddClick {
            clear_selection(ctx, memory, hwnd, in_range);
        }
        let wanted: Vec<_> = runs.iter().flat_map(|&(s, e)| s..e).map(|i| (i, LVIS_SELECTED, LVIS_SELECTED)).collect();
        set_states(ctx, memory, hwnd, &wanted);
    } else {
        let wanted: Vec<_> = (0..count).map(|i| (i, if in_range(i) { LVIS_SELECTED } else { 0 }, LVIS_SELECTED)).collect();
        set_states(ctx, memory, hwnd, &wanted);
    }
    let mask = if how == Range::Key { LVIS_FOCUSED } else { LVIS_SELECTED | LVIS_FOCUSED };
    if move_focus(ctx, memory, hwnd, index, mask) && how == Range::AddClick {
        change_item(ctx, memory, hwnd, index, LVIS_FOCUSED, LVIS_FOCUSED);
    }
}

/// Item `index` pressed with the left button and the keys of the
/// message's wParam (MK_CONTROL, MK_SHIFT), as Windows' list selects
/// (#743, #1243): Ctrl toggles it, Shift selects the range from the
/// selection mark, both add that range; without them it is selected
/// alone, unless it is selected already: then it is asked to be selected
/// and focused ("new 3 old 3"; the focus moved to it, "2 0/1", "1 3/2")
/// and the others stay selected until the button is let go without a
/// drag (true: `keep_pressed`), so all of them can be dragged. An
/// LVS_SINGLESEL list selects the one item.
pub(super) fn click_selection(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, keys: u32) -> bool {
    let selected = is_selected(ctx, hwnd, index);
    let (ctrl, shift) = (keys & MK_CONTROL != 0, keys & MK_SHIFT != 0);
    if single_selection(ctx, hwnd) || !(ctrl || shift) {
        if selected {
            // (The selection mark too: "r A c1" mark 1, lv1243b.)
            with_list(ctx, hwnd, |list| list.mark = Some(index));
            move_focus(ctx, memory, hwnd, index, LVIS_SELECTED | LVIS_FOCUSED);
            return !single_selection(ctx, hwnd);
        }
        set_selection(ctx, memory, hwnd, index);
    } else if ctrl && shift {
        select_range(ctx, memory, hwnd, index, Range::AddClick);
    } else if ctrl {
        // The focus taken, the item's selection toggled, the focus given
        // (lv1243: "1 0/1", "2 2/0", "2 1/0").
        let toggled = if selected { 0 } else { LVIS_SELECTED };
        let taken = match focused_item(ctx, hwnd).filter(|&f| f != index) {
            Some(focused) => change_item(ctx, memory, hwnd, focused, 0, LVIS_FOCUSED),
            None => true,
        };
        if taken {
            change_item(ctx, memory, hwnd, index, toggled, LVIS_SELECTED);
            change_item(ctx, memory, hwnd, index, LVIS_FOCUSED, LVIS_FOCUSED);
        }
        with_list(ctx, hwnd, |list| list.mark = Some(index));
    } else {
        select_range(ctx, memory, hwnd, index, Range::Click);
    }
    false
}

/// A press `click_selection` kept, let go without a drag: the other
/// items deselected, before NM_CLICK (lv1243: "r A c2" "2 3/3", then
/// "1 0/2", then NM_CLICK).
pub(super) fn keep_pressed(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) {
    // (A virtual list's selection goes whole, #765: only when it is more
    // than this item; lv1243 "rW c1 c1" nothing before NM_CLICK.)
    let (virtual_list, count) = with_list(ctx, hwnd, |list| (list.items.is_virtual(), list.items.selected_count()));
    if !virtual_list {
        clear_selection(ctx, memory, hwnd, |i| i == index);
    } else if count > 1 {
        set_selection(ctx, memory, hwnd, index);
    }
}

/// Whether a click on item `index`'s label is selected again after
/// NM_CLICK (`reselect`), as Windows' list (lv1237, lv1243): when the list
/// had the keyboard focus and the item was selected (version 6: and
/// focused, and the only one selected: lv2398.c "click", "real-many")
/// before the click; not after a click on its image or state image.
/// Not at once: when the wait for a double click is over, by the timer
/// that edits the label of a list with LVS_EDITLABELS (#2398; lv2398.c
/// "click": NM_CLICK, then nothing until the list's WM_TIMER 42 half a
/// second later, then "new 0 old 2" and "new 3 old 1", however the click
/// came: sent, posted or real, the pointer over the item or not).
pub(super) fn reselects(had_focus: bool, on_label: bool, state_before: u32, version_6: bool, others_selected: bool) -> bool {
    let wanted = if version_6 { LVIS_SELECTED | LVIS_FOCUSED } else { LVIS_SELECTED };
    had_focus && on_label && state_before & wanted == wanted && !(version_6 && others_selected)
}

/// The item the timer of a click on item `clicked`'s label (`reselects`)
/// selects again, `focused` being the focused item when it comes
/// (lv2398.c "after"): version 5 the focused item, whichever it is by
/// then ("char-found": item 5 after "c" went there; "state-other");
/// version 6 the item clicked while it still has the focus (nothing
/// after a character, a key or LVM_SETITEMSTATE moved the focus).
pub(super) fn reselected(version_6: bool, clicked: usize, focused: Option<usize>) -> Option<usize> {
    focused.filter(|&item| !version_6 || item == clicked)
}

/// What forgets the click whose timer `reselects` started, in version 5
/// (lv2398.c "after": no change after "delete", "delete-other", "bar"
/// and "right"; version 6 selects again after each of them): an item
/// deleted, WM_VSCROLL, the right button. Another click and a double
/// click forget it in both. Characters, keys, the focus going and
/// coming, LVM_SETITEMSTATE and LVM_ENSUREVISIBLE do not. (A list with
/// LVS_EDITLABELS, whose timer edits the label, was not measured: it
/// keeps its click.)
pub(super) fn forget_click(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let editable = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & LVS_EDITLABELS != 0);
    if ctx.shared.borrow().uxtheme.themed || editable {
        return;
    }
    with_list(ctx, hwnd, |list| list.slow_click = None);
    edit_timer(ctx, memory, hwnd, false);
}

/// When the timer of a click on a selected item's label comes
/// (`reselects`, `reselected`): the item is selected alone, as Windows'
/// (lv1237, lv1243, lv2398: "new 0 old 2" and "new 3 old 1"; one not
/// selected any more "new 3 old 1" alone; with others selected by then,
/// each deselected first). `clicked`: the item the click was on.
pub(super) fn reselect(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, clicked: usize) {
    let themed = ctx.shared.borrow().uxtheme.themed;
    if let Some(index) = reselected(themed, clicked, focused_item(ctx, hwnd)) {
        // (The selection mark stays: "state-other", "mark 2" still with
        // item 5 selected again.)
        let mark = with_list(ctx, hwnd, |list| list.mark);
        set_selection(ctx, memory, hwnd, index);
        if is_window(ctx, hwnd) {
            with_list(ctx, hwnd, |list| list.mark = mark);
        }
    }
}

/// A key moved to item `index` (Space: on it), as Windows' list selects
/// (#743, #1243): alone without Shift or Ctrl (and in an LVS_SINGLESEL
/// list); Shift selects the range from the selection mark; Ctrl moves
/// only the focus, and Ctrl+Space toggles the item.
pub(super) fn key_selection(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, space: bool) {
    let (shift, ctrl) = {
        let shared = ctx.shared.borrow();
        (shared.gui.keys[0x10] & 0x80 != 0, shared.gui.keys[0x11] & 0x80 != 0)
    };
    if single_selection(ctx, hwnd) || !(shift || ctrl) {
        set_selection(ctx, memory, hwnd, index);
    } else if shift {
        select_range(ctx, memory, hwnd, index, Range::Key);
    } else if space {
        // (lv1243: "^kspace" "3 2/0" alone, the focus there already.)
        let selected = is_selected(ctx, hwnd, index);
        change_item(ctx, memory, hwnd, index, if selected { 0 } else { LVIS_SELECTED }, LVIS_SELECTED);
        if !selected {
            with_list(ctx, hwnd, |list| list.mark = Some(index));
        }
        if focused_item(ctx, hwnd) != Some(index) {
            move_focus(ctx, memory, hwnd, index, LVIS_FOCUSED);
        }
    } else {
        move_focus(ctx, memory, hwnd, index, LVIS_FOCUSED);
    }
    ensure_visible(ctx, hwnd, index);
    // (Version 6's report that asks its parent for its items asks the
    // indent of the item a key went to once more, as LVM_ENSUREVISIBLE
    // does, #2357; lv2356.c "outside", "key 40": "item 3 sub 0 mask 10
    // max -1" twice after "LVN_ITEMCHANGED item 3 ... new 3 old 0".)
    if ctx.shared.borrow().uxtheme.themed {
        indent_after_change(ctx, memory, hwnd, index);
    }
}

/// Space on the focused item `index` that is selected: it is asked to be
/// selected again ("new 2 old 2", lv1237), the others staying selected.
pub(super) fn space_on_selected(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) {
    if with_list(ctx, hwnd, |list| list.items.is_virtual()) {
        return;
    }
    change_item(ctx, memory, hwnd, index, LVIS_SELECTED, LVIS_SELECTED);
}

/// LVM_DELETEITEM's item first deselected, as Windows' (lv1243): asked
/// ("new 0 old 2", "new 0 old 0" of one not selected) and told when it
/// was selected. The item goes whatever the parent answers.
pub(super) fn deselect_deleted(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) {
    change_item(ctx, memory, hwnd, index, 0, LVIS_SELECTED);
}
