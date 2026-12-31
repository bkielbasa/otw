//! Where an item added at the end of a menu bar goes (#2261).
//!
//! A menu bar may end in the buttons of a maximized MDI child: items
//! whose bitmap is HBMMENU_SYSTEM (1), HBMMENU_MBAR_RESTORE (2),
//! HBMMENU_MBAR_MINIMIZE (3), HBMMENU_MBAR_CLOSE (5) or
//! HBMMENU_MBAR_CLOSE_D (6). Windows keeps them last
//! (`scripts/windows-oracle/gui2261b.c`, part `menu`, the same on Server
//! 2025 and 2022, 64-bit and 32-bit): an item put at the end of a menu
//! made by CreateMenu (AppendMenu, InsertMenu and InsertMenuItem at -1
//! or past the last item) goes before the run of such items the menu
//! ends in, whatever their ids. The first item is never passed (the
//! child's system menu is the first of such a bar), an item that is such
//! a button itself goes last, and a popup menu (CreatePopupMenu) has no
//! such rule, nor have the other HBMMENU_ values (7 to 11, -1) or a real
//! bitmap.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{GuestMenu, MenuItem};

/// Whether `bitmap` is one of a menu bar's buttons (see the module).
fn bar_button(bitmap: u64) -> bool {
    matches!(bitmap, 1 | 2 | 3 | 5 | 6)
}

/// The place of `new` put at the end of `menu`: before the menu bar
/// buttons it ends in.
pub(super) fn end_place(menu: &GuestMenu, new: &MenuItem) -> usize {
    let mut place = menu.items.len();
    if menu.popup || bar_button(new.bitmap) {
        return place;
    }
    while place > 1 && bar_button(menu.items[place - 1].bitmap) {
        place -= 1;
    }
    place
}

#[cfg(test)]
#[path = "bar_end_tests.rs"]
mod tests;
