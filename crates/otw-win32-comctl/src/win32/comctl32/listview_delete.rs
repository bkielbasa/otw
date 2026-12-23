//! A list view's items coming and going as its parent hears of them:
//! LVN_INSERTITEM, LVN_DELETEITEM and LVN_DELETEALLITEMS (where programs
//! free what an item's lParam points to), as Windows' list sends them in
//! both comctl32 versions (#1524; `scripts/windows-oracle/lv1066.c`
//! rounds lv1243 and lv1524, runs 51242316271, 51249504513 and
//! 51249890410, Windows Server 2025 and 2022 the same).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) const LVN_INSERTITEM: u32 = -102i32 as u32;
pub(super) const LVN_DELETEITEM: u32 = -103i32 as u32;
pub(super) const LVN_DELETEALLITEMS: u32 = -104i32 as u32;

/// Whether `hwnd` is still a list view (the parent may destroy it from a
/// notification; `with_list` would make it again).
fn listed(ctx: &ApiContext, hwnd: u32) -> bool {
    user::is_window(ctx, hwnd) && ctx.shared.borrow().gui.ext.find::<Controls>().is_some_and(|c| c.list_views.contains_key(&hwnd))
}

/// LVN_INSERTITEM of item `at`, once it is in the list (LVM_GETITEMCOUNT
/// counts it): iItem where it went (a sorted list's place, a virtual
/// list's index), lParam 0 whatever the item's, the rest 0.
pub(super) fn told_inserted(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, at: usize) {
    notify_item_param(ctx, memory, hwnd, LVN_INSERTITEM, at as i32, 0);
}

/// LVM_DELETEITEM of item `index`: whether it was there. The item first
/// deselected (asked "0/2", or "0/0" of one not selected; a virtual list
/// only told when it was selected), then, were it focused, the focus
/// given to the item after it (the one before it when it is the last),
/// as LVM_SETITEMSTATE gives it ("3 1/0" asked, "2 0/1" asked and told,
/// "3 1/0" told); then LVN_DELETEITEM, iItem and the item's lParam (a
/// virtual list's 0), the item still in the list; then it goes. The
/// selection mark on it stays where it was, the last item's on the one
/// before it ("r F S2 d2" 2, "r F S5 d5" 4).
pub(super) fn delete_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) -> bool {
    if with_list(ctx, hwnd, |list| list.items.state(index).is_none()) {
        return false;
    }
    deselect_deleted(ctx, memory, hwnd, index);
    let heir = with_list(ctx, hwnd, |list| {
        let focused = list.items.state(index).is_some_and(|s| s & LVIS_FOCUSED != 0);
        let len = list.items.len();
        focused.then(|| if index + 1 < len { Some(index + 1) } else { index.checked_sub(1) }).flatten()
    });
    if let Some(heir) = heir.filter(|_| listed(ctx, hwnd)) {
        set_state(ctx, memory, hwnd, heir, LVIS_FOCUSED, LVIS_FOCUSED);
    }
    if !listed(ctx, hwnd) {
        return false;
    }
    notify_list(ctx, memory, hwnd, LVN_DELETEITEM, index as i32, 0, 0, 0);
    if !listed(ctx, hwnd) {
        return false;
    }
    with_list(ctx, hwnd, |list| {
        let removed = list.items.remove(index);
        if removed {
            list.free_slot = 0;
            let left = list.items.len();
            list.mark = list.mark.and_then(|m| match m.cmp(&index) {
                core::cmp::Ordering::Less => Some(m),
                core::cmp::Ordering::Greater => Some(m - 1),
                core::cmp::Ordering::Equal if m < left => Some(m),
                core::cmp::Ordering::Equal => m.checked_sub(1),
            });
        }
        removed
    })
}

/// LVM_DELETEALLITEMS (`destroying` false) and WM_DESTROY: LVN_DELETEALLITEMS
/// (iItem -1, sent of an empty list too) and, unless the parent answers
/// nonzero, LVN_DELETEITEM of every item from the last, each with its
/// lParam; a kept item goes as it is told (LVM_GETITEMCOUNT 6, 5, ... 1
/// then), a virtual list's count stays until the end. Nothing is asked
/// or told of the selection. A virtual list being destroyed tells
/// nothing. The items are left to the caller to clear.
pub(super) fn delete_all_told(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, destroying: bool) {
    let (count, virtual_list) = with_list(ctx, hwnd, |list| (list.items.len(), list.items.is_virtual()));
    if destroying && virtual_list {
        return;
    }
    if notify_list(ctx, memory, hwnd, LVN_DELETEALLITEMS, -1, 0, 0, 0) != 0 {
        return;
    }
    for index in (0..count).rev() {
        if !listed(ctx, hwnd) || with_list(ctx, hwnd, |list| list.items.len()) <= index {
            return;
        }
        notify_list(ctx, memory, hwnd, LVN_DELETEITEM, index as i32, 0, 0, 0);
        if !virtual_list && listed(ctx, hwnd) {
            with_list(ctx, hwnd, |list| list.items.remove(index));
        }
    }
}
