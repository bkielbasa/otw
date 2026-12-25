//! The tree's own font (#2235): a tree given no font measures and draws
//! in the icon title font as the system has it (Segoe UI 9 until a
//! program sets another), a font of its own that WM_GETFONT answers, as a
//! list view does (`comctl32::listview_layout::own_font`).
//!
//! Windows (`scripts/windows-oracle/tv2222.c`, its "fonts" section, run
//! 51849997690, Windows Server 2022 and 2025, comctl32 versions 5 and
//! 6): a tree as made has "font 'Segoe UI' height -12 weight 400" and
//! items 18 high; with DEFAULT_GUI_FONT 16, with SYSTEM_FONT 18, with
//! Arial -20 26; after WM_SETFONT of 0 'Segoe UI' -12 and 18 again.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::with_tree;
use crate::win32::{user, ApiContext};

/// Make the tree's own font and set it as the window's: as the tree is
/// made and at WM_SETFONT of 0.
pub(super) fn own_font(ctx: &ApiContext, hwnd: u32) -> u32 {
    let lf = user::icon_title_font(&ctx.shared.borrow().gui);
    let font = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        window.font = font;
    }
    with_tree(ctx, hwnd, |tree| tree.own_font = font);
    font
}

/// Delete the tree's own font, if it has one still: as it takes another
/// font and as it is destroyed.
pub(super) fn drop_own_font(ctx: &ApiContext, hwnd: u32) {
    let font = with_tree(ctx, hwnd, |tree| core::mem::take(&mut tree.own_font));
    if font != 0 {
        ctx.shared.borrow_mut().gdi.objects.remove(&font);
    }
}
