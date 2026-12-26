//! DestroyMenu of a menu that is still another menu's submenu (#2261).
//!
//! On Windows the handle is no menu from then on (IsMenu FALSE,
//! GetMenuInfo and GetMenuItemCount fail, a second DestroyMenu fails with
//! ERROR_INVALID_MENU_HANDLE), but the item that named it keeps its
//! popup: GetSubMenu and GetMenuItemInfo still give the handle, the item
//! is still MF_POPUP, and tracked, the submenu opens and its items are
//! chosen as before (`scripts/windows-oracle/gui2261b.c`, part `deadsub`,
//! the same on Server 2025 and 2022, 64-bit and 32-bit; replayed by
//! `destroyed_tests`). OTW dropped the menu and left the item naming
//! nothing: the tracked popup opened no submenu for it and no key ever
//! chose anything, so a program that posts keys to its menu until one
//! is chosen never left TrackPopupMenu.
//!
//! So such a menu is kept, marked: the tracking finds it, IsMenu and
//! the MENUINFO functions do not. It goes when the menu that names it
//! does.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeSet;

use crate::win32::GuiState;

/// The menus destroyed while another menu's item named them.
#[derive(Default)]
struct Destroyed(BTreeSet<u32>);

/// Whether `menu` is a menu to the program: there, and not destroyed.
pub(super) fn is_menu(gui: &GuiState, menu: u32) -> bool {
    gui.menus.contains_key(&menu) && !gui.ext.get::<Destroyed>().0.contains(&menu)
}

/// `menu` and the submenus its items name, dropped.
fn remove(gui: &mut GuiState, menu: u32, depth: usize) {
    if depth > 8 {
        return;
    }
    gui.ext.get_mut::<Destroyed>().0.remove(&menu);
    if let Some(record) = gui.menus.remove(&menu) {
        for item in record.items {
            if item.submenu != 0 {
                remove(gui, item.submenu, depth + 1);
            }
        }
    }
}

/// DestroyMenu(`menu`): whether it was a menu.
pub(super) fn destroy(gui: &mut GuiState, menu: u32) -> bool {
    if !is_menu(gui, menu) {
        return false;
    }
    let named = gui.menus.iter().any(|(&other, record)| other != menu && record.items.iter().any(|item| item.submenu == menu));
    if named {
        gui.ext.get_mut::<Destroyed>().0.insert(menu);
    } else {
        remove(gui, menu, 0);
    }
    true
}

#[cfg(test)]
#[path = "destroyed_tests.rs"]
mod tests;
