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
//!   They can be sized: no smaller than 625 x 182 (Save As) or 625 x 306
//!   (Open), no larger than the work area (their WM_GETMINMAXINFO).
//! * A place left by an earlier item dialog of the same program (or of
//!   the same IFileDialog::SetClientGuid; `filedlg_kept::Places`, #2315)
//!   replaces this: the size always, the corner when the dialog has no
//!   owner or its owner's window is where the earlier one's was
//!   (`item_place_kept`; `testdata/filedlg2315-windows.txt`).
//!
//! * The owner counts as the top-level window it is in (#2464;
//!   `scripts/windows-oracle/fdplace2464.c`, kept in
//!   `testdata/fdplace2464-windows.txt`): a child window anywhere in it,
//!   with a size or none, visible or not, gives that window's client
//!   corner, and that window's corner is what a kept place goes by. A
//!   hidden, message-only or owned window, another thread's and another
//!   process's count as any other; a minimised one is at -32000 and the
//!   dialog so at the work area's corner. No owner named is no owner,
//!   whatever window is active.
//! * GetOpenFileName with an old-style hook comes up 54 right of and 39
//!   below that corner, pulled back into the work area alike, and keeps
//!   no place.
//!
//! The 54, 39, 625 x 480, 664 x 510 and the least sizes were measured at
//! 96 DPI only (the runner has no other); for a DPI aware program at
//! another DPI they are scaled as Windows scales a dialog's sizes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::dpi;
use crate::win32::filedlg_kept::Place;
use crate::win32::gfx::Rect;
use crate::win32::user;
use crate::win32::{ApiContext, GuestMemory};

/// The item dialogs' smallest first size, and the size they are placed
/// as before they get their own (96 DPI).
const ITEM_SMALLEST: (i32, i32) = (625, 480);
const ITEM_PLACED_AS: (i32, i32) = (664, 510);
/// The least an item dialog can be sized to: Save As, Open (96 DPI).
const ITEM_LEAST_SAVE: (i32, i32) = (625, 182);
const ITEM_LEAST_OPEN: (i32, i32) = (625, 306);
/// How far above the work area's bottom a dialog pulled back into it ends.
const ABOVE_BOTTOM: i32 = 4;
/// How far in its owner's client area an old-style dialog comes up (96 DPI).
const OLD_STYLE_IN: (i32, i32) = (54, 39);

const SWP_NOZORDER: u32 = 0x4;
const SWP_NOACTIVATE: u32 = 0x10;

/// The corner of a dialog of `size` whose owner's client area is at
/// `owner` on the screen (None: no owner), in the work area `work`.
pub fn origin(owner: Option<(i32, i32)>, size: (i32, i32), work: Rect) -> (i32, i32) {
    let (x, y) = owner.unwrap_or((0, 0));
    (x.min(work.right - size.0).max(work.left), y.min(work.bottom - ABOVE_BOTTOM - size.1).max(work.top))
}

/// [`origin`] of a dialog with an old-style hook, for sizes at `dpi`: as
/// far into its owner's client area as `OLD_STYLE_IN`, pulled back alike.
pub fn old_origin(owner: Option<(i32, i32)>, size: (i32, i32), work: Rect, dpi: u32) -> (i32, i32) {
    let (x, y) = owner.unwrap_or((0, 0));
    origin(Some((x + dpi::scale(OLD_STYLE_IN.0, dpi), y + dpi::scale(OLD_STYLE_IN.1, dpi))), size, work)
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

/// The least an item dialog can be sized to (its ptMinTrackSize), Save
/// As and Open, at `dpi`.
pub fn item_least(save: bool, dpi: u32) -> (i32, i32) {
    let (w, h) = if save { ITEM_LEAST_SAVE } else { ITEM_LEAST_OPEN };
    (dpi::scale(w, dpi), dpi::scale(h, dpi))
}

/// An item dialog's place when an earlier one left `kept`: its size
/// always; its corner too when the dialog has no owner, or its owner's
/// window is where the earlier dialog's owner's was (`owner_at`; its
/// size does not count). Else it comes up at its owner's client area's
/// corner (`owner`) as a first one does, at the size kept.
pub fn item_place_kept(kept: &Place, owner: Option<(i32, i32)>, owner_at: Option<(i32, i32)>, work: Rect, dpi: u32) -> (i32, i32, i32, i32) {
    let (x, y, w, h) = kept.rect;
    if owner.is_none() || owner_at == kept.owner {
        return (x, y, w, h);
    }
    let (x, y) = origin(owner, (dpi::scale(ITEM_PLACED_AS.0, dpi), dpi::scale(ITEM_PLACED_AS.1, dpi)), work);
    (x.min(work.right - w).max(work.left), y.min(work.bottom - h).max(work.top), w, h)
}

/// The corner of `owner`'s top-level window and that one's client area's
/// on the screen (None: no owner, or no window any more): this process's
/// window or another's, as its process last told (`embed`).
pub fn owner_corners(ctx: &ApiContext, owner: u32) -> Option<((i32, i32), (i32, i32))> {
    if owner == 0 {
        return None;
    }
    let own = user::top_corners(&ctx.shared.borrow().gui, owner);
    own.or_else(|| crate::win32::embed::foreign_top_corners(ctx, owner))
}

/// Where `owner`'s top-level window is on the screen (None: no owner).
pub fn owner_at(ctx: &ApiContext, owner: u32) -> Option<(i32, i32)> {
    owner_corners(ctx, owner).map(|(window, _)| window)
}

/// What a dialog is, for its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// An item dialog, and the place an earlier one left.
    Item(Option<Place>),
    /// One with an Explorer-style hook or template, at its own size.
    Explorer,
    /// One with an old-style hook, at its own size.
    OldStyle,
}

/// Whether the owner the program named (0: none) is no window any more:
/// Windows then shows no file dialog and fails the call (#2472;
/// fdplace2464.c, owner destroyed).
pub fn owner_gone(ctx: &ApiContext, owner: u32) -> bool {
    owner != 0 && user::names_no_window(ctx, owner)
}

/// Put `dialog` (made, its controls placed, not shown yet) where Windows
/// shows it: by `owner` (0: none), as its `kind` has it.
pub fn settle(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, owner: u32, kind: Kind) {
    let (at, corner) = owner_corners(ctx, owner).unzip();
    let (x, y, w, h) = {
        let shared = ctx.shared.borrow();
        let gui = &shared.gui;
        let Some(window) = gui.window(dialog) else {
            return;
        };
        let work = user::work_area(gui);
        let dpi = user::frame_metrics(gui).dpi;
        let size = (window.width, window.height);
        let own = |(x, y): (i32, i32)| (x, y, size.0, size.1);
        match kind {
            Kind::Item(Some(kept)) => item_place_kept(&kept, corner, at, work, dpi),
            Kind::Item(None) => item_place(corner, gui.screen, work, dpi),
            Kind::Explorer => own(origin(corner, size, work)),
            Kind::OldStyle => own(old_origin(corner, size, work, dpi)),
        }
    };
    user::set_window_pos(ctx, memory, dialog, 0, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
}

/// Put an Explorer-style `dialog` with a hook or template, the program's
/// own dialog not made yet, at its first place: the hook's WM_INITDIALOG
/// finds it there (#2471; fdplace2464.c). Its corner then.
pub fn settle_first(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, owner: u32) -> Option<(i32, i32)> {
    settle(ctx, memory, dialog, owner, Kind::Explorer);
    ctx.shared.borrow().gui.window(dialog).map(|w| (w.x, w.y))
}

/// The program's dialog is inside (a template's room added): a dialog
/// still at `first` (`settle_first`) is pulled back into the work area at
/// the size it has now; one the hook moved stays where the hook put it.
pub fn settle_grown(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, owner: u32, first: Option<(i32, i32)>) {
    let now = ctx.shared.borrow().gui.window(dialog).map(|w| (w.x, w.y));
    if now == first {
        settle(ctx, memory, dialog, owner, Kind::Explorer);
    }
}

#[cfg(test)]
#[path = "filedlg_place_tests.rs"]
mod tests;
