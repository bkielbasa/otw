//! Where a file dialog comes up and how big (#2253), as measured on
//! Windows Server 2025 and 2022 (`scripts/windows-oracle/filedlg2253.c`,
//! kept in `testdata/filedlg2253-windows.txt`):
//!
//! * An Explorer-style GetOpenFileName / GetSaveFileName dialog comes up
//!   with its corner at its owner's client area's corner, at the
//!   screen's corner without an owner, and is pulled back into the work
//!   area when it would reach past its right edge or lower than 4 pixels
//!   above its bottom edge. It is not centred.
//! * The item dialogs (IFileOpenDialog, IFileSaveDialog) come up there
//!   too, placed as a window of 664 x 510 and then given their size:
//!   half the screen each way, 625 x 480 at least, and moved back inside
//!   the work area (to its very edge) when that size reaches past it.
//!   They can be sized. A placement left by an earlier dialog of the same
//!   program (or of the same IFileDialog::SetClientGuid) replaces all
//!   this on Windows; OTW keeps none, so every dialog is a first one.
//!
//! The 625 x 480 and 664 x 510 were measured at 96 DPI only (the runner
//! has no other); for a DPI aware program at another DPI they are scaled
//! as Windows scales a dialog's sizes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::dpi;
use crate::win32::gfx::Rect;
use crate::win32::user;
use crate::win32::{ApiContext, GuestMemory};

/// The item dialogs' smallest first size, and the size they are placed
/// as before they get their own (96 DPI).
const ITEM_SMALLEST: (i32, i32) = (625, 480);
const ITEM_PLACED_AS: (i32, i32) = (664, 510);
/// How far above the work area's bottom a dialog pulled back into it ends.
const ABOVE_BOTTOM: i32 = 4;

const SWP_NOZORDER: u32 = 0x4;
const SWP_NOACTIVATE: u32 = 0x10;

/// The corner of a dialog of `size` whose owner's client area is at
/// `owner` on the screen (None: no owner), in the work area `work`.
pub fn origin(owner: Option<(i32, i32)>, size: (i32, i32), work: Rect) -> (i32, i32) {
    let (x, y) = owner.unwrap_or((0, 0));
    (x.min(work.right - size.0).max(work.left), y.min(work.bottom - ABOVE_BOTTOM - size.1).max(work.top))
}

/// An item dialog's first size on a screen of `screen`, for sizes at
/// `dpi`: half the screen, the smallest size at least, the work area at
/// most.
pub fn item_size(screen: (i32, i32), work: Rect, dpi: u32) -> (i32, i32) {
    let smallest = (dpi::scale(ITEM_SMALLEST.0, dpi), dpi::scale(ITEM_SMALLEST.1, dpi));
    ((screen.0 / 2).max(smallest.0).min(work.width()), (screen.1 / 2).max(smallest.1).min(work.height()))
}

/// An item dialog's place: its corner and its size.
pub fn item_place(owner: Option<(i32, i32)>, screen: (i32, i32), work: Rect, dpi: u32) -> (i32, i32, i32, i32) {
    let (w, h) = item_size(screen, work, dpi);
    let (x, y) = origin(owner, (dpi::scale(ITEM_PLACED_AS.0, dpi), dpi::scale(ITEM_PLACED_AS.1, dpi)), work);
    (x.min(work.right - w).max(work.left), y.min(work.bottom - h).max(work.top), w, h)
}

/// Put `dialog` (made, its controls placed, not shown yet) where Windows
/// shows it: by `owner` (0: none), an item dialog (`item`) at its size.
pub fn settle(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, owner: u32, item: bool) {
    let (x, y, w, h) = {
        let shared = ctx.shared.borrow();
        let gui = &shared.gui;
        let Some(window) = gui.window(dialog) else {
            return;
        };
        let work = user::work_area(gui);
        let corner = (owner != 0 && gui.window(owner).is_some()).then(|| user::client_screen_origin(gui, owner));
        if item {
            item_place(corner, gui.screen, work, user::frame_metrics(gui).dpi)
        } else {
            let (x, y) = origin(corner, (window.width, window.height), work);
            (x, y, window.width, window.height)
        }
    };
    user::set_window_pos(ctx, memory, dialog, 0, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
}

#[cfg(test)]
#[path = "filedlg_place_tests.rs"]
mod tests;
