//! MF_POPUP and MIIM_SUBMENU with a number that is no menu (#2720) or with
//! the menu itself (#2726).
//!
//! Windows (`scripts/windows-oracle/popid2720.c`, runs 52463954637 and
//! 52464505930, the same on Server 2025 and 2022, 64-bit and 32-bit;
//! replayed by `popup_id_tests`):
//!
//! * AppendMenu, InsertMenu and ModifyMenu with MF_POPUP take `uIDNewItem`
//!   as the item's ID in any case, and as its submenu only when it is a
//!   menu. With a number, a destroyed menu or a window the item is a plain
//!   command of that ID: TRUE, though the last error is
//!   ERROR_INVALID_MENU_HANDLE; NULL is a command of ID 0, no error.
//!   ModifyMenu takes such an item's old submenu away. 32-bit foobar2000
//!   makes all its commands so, and OTW gave each an arrow and an empty
//!   popup.
//! * InsertMenuItem and SetMenuItemInfo with such an hSubMenu do nothing:
//!   FALSE, ERROR_INVALID_PARAMETER. NULL is no submenu.
//! * Given the menu itself as a submenu, all five answer TRUE and give the
//!   item another, new and empty popup menu for its submenu, while keeping
//!   the menu's handle as `wID` when set (#2726).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{destroyed::is_menu, MF_POPUP};
use crate::win32::{ApiContext, GuiState, SharedState};

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INVALID_MENU_HANDLE: u32 = 1401;

/// The flags and the submenu (0: none) of an item made with `flags` and
/// `id`: MF_POPUP only for a menu.
pub(super) fn popup_or_command(shared: &mut SharedState, flags: u32, id: u32) -> (u32, u32) {
    if flags & MF_POPUP == 0 {
        return (flags, 0);
    }
    if is_menu(&shared.gui, id) {
        return (flags, id);
    }
    if id != 0 {
        shared.last_error = ERROR_INVALID_MENU_HANDLE;
    }
    (flags & !MF_POPUP, 0)
}

/// Whether a MENUITEMINFO's hSubMenu can be taken: a menu or none; the
/// last error says why not.
pub(super) fn submenu_taken(ctx: &ApiContext, submenu: u32) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let taken = submenu == 0 || is_menu(&shared.gui, submenu);
    if !taken {
        shared.last_error = ERROR_INVALID_PARAMETER;
    }
    taken
}

/// The submenu `target` keeps when given `submenu`: another, new and empty
/// popup menu when `submenu` is `target` itself (#2726).
pub(super) fn submenu_for(gui: &mut GuiState, target: u32, submenu: u32) -> u32 {
    if submenu != 0 && submenu == target {
        super::alloc_menu(gui, true)
    } else {
        submenu
    }
}

#[cfg(test)]
#[path = "popup_id_tests.rs"]
mod tests;
