//! The item a press on no item names in its NM_CLICK, NM_DBLCLK and
//! NM_RCLICK (#1526).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// NMITEMACTIVATE's iItem of a press at client (x, y) that is on no item
/// (it selects nothing and takes the selection away): the item
/// LVM_HITTEST finds there with LVHT_NOWHERE (a list view's cell past its
/// label's text, both versions), and in version 6's report view the row
/// whose first column is there, past its label's text (LVM_SUBITEMHITTEST's
/// item of subitem 0); else -1 (in other columns, past the columns,
/// below the rows, version 5's report view).
///
/// Measured on Windows Server 2025 and 2022 (lv1066.c round lv1526, run
/// 51253222556; lv1243 round a, run 51242316271, "r c2"): a list of 4
/// items, item 3 selected and focused, a click on item 1's row at x 96
/// in a first column of 100 deselects item 3 and tells "NM_CLICK item 1
/// sub 0" in version 6, "item -1 sub 0" in version 5; at x 108 in the
/// second column "item -1 sub 1" in both; in the list view at x 92 in
/// item 1's cell "item 1 sub 0" in both. NM_DBLCLK and NM_RCLICK the
/// same; no LVN_ITEMACTIVATE.
pub(super) fn told_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, x: i32, y: i32) -> i32 {
    let (hit, _, _) = hit_test(ctx, memory, hwnd, x, y, false);
    if hit >= 0 {
        return hit;
    }
    if view_of(ctx, hwnd) != LVS_REPORT || !ctx.shared.borrow().uxtheme.themed {
        return -1;
    }
    match hit_test(ctx, memory, hwnd, x, y, true) {
        (item, 0, _) => item,
        _ => -1,
    }
}
