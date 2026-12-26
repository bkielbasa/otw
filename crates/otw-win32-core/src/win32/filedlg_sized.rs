//! The size and place an Explorer-style file dialog leaves to the next
//! one (#2360), as measured on Windows Server 2025 and 2022 at 96 DPI
//! (`scripts/windows-oracle/filedlg2408.c`, groups kept and kept-again,
//! kept in `testdata/filedlg2408-windows.txt`; first seen by
//! `filedlg2345.c`, group sizes):
//!
//! * Every Explorer-style GetOpenFileName / GetSaveFileName dialog that
//!   is no item dialog (one with a hook or a template, one without the
//!   bar of places) leaves its window's rectangle as it closes, cancelled
//!   or with a file chosen, sizable or not. Open and Save As share it,
//!   and it belongs to the program's name: it is there after the program
//!   started again.
//! * A dialog that can be sized (OFN_ENABLESIZING, and the one without
//!   the bar of places and without a hook) comes up with it: the size
//!   left, no smaller either way than the dialog's own least size (a
//!   dialog left 500 x 400 by one without the bar of places: 571 x 424),
//!   its controls placed as if it had been sized to it; and the place
//!   left when it has no owner or its owner's window is where the last
//!   dialog's owner's was, else its owner's client area's corner as a
//!   first dialog.
//! * A dialog that cannot be sized comes up at its own size and place,
//!   whatever was left; what it leaves is its own rectangle, so the
//!   sizable one after it comes up small again (and where that one was).
//!
//! OTW keeps it in the user's hive with what `filedlg_kept` keeps, under
//! the program's name for its hooked dialogs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::filedlg_kept::Place;
use crate::win32::gfx::Rect;

const SIZES: &str = "Software\\OTW\\FileDialogs\\Sizes";

/// As kept: the rectangle, an owner or not, the owner's corner; each
/// four bytes.
fn bytes(place: &Place) -> Vec<u8> {
    let (x, y, w, h) = place.rect;
    let numbers = [x, y, w, h, i32::from(place.owner.is_some()), place.owner.map_or(0, |o| o.0), place.owner.map_or(0, |o| o.1)];
    numbers.iter().flat_map(|n| n.to_le_bytes()).collect()
}

fn from_bytes(data: &[u8]) -> Option<Place> {
    if data.len() != 28 {
        return None;
    }
    let n: Vec<i32> = data.chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    (n[2] > 0 && n[3] > 0).then(|| Place { rect: (n[0], n[1], n[2], n[3]), owner: (n[4] != 0).then_some((n[5], n[6])) })
}

/// What the program's last Explorer-style dialog left.
pub fn left(ctx: &ApiContext) -> Option<Place> {
    filedlg_kept::value(ctx, SIZES, &Client::Hooked).and_then(|data| from_bytes(&data))
}

/// A dialog closed at `place`.
pub fn keep(ctx: &ApiContext, place: &Place) {
    filedlg_kept::set_value(ctx, SIZES, &Client::Hooked, &bytes(place));
}

/// Where a sizable dialog whose least size is `least` comes up when
/// `kept` was left: at the size left, `least` at least; at the place
/// left when it has no owner (`corner`, its owner's client area's corner
/// on the screen, None) or its owner's window is where the last
/// dialog's owner's was (`owner_at`), else at `corner` as a first dialog
/// (`filedlg_place::origin`).
pub fn place_kept(kept: &Place, least: (i32, i32), corner: Option<(i32, i32)>, owner_at: Option<(i32, i32)>, work: Rect) -> (i32, i32, i32, i32) {
    let (x, y, w, h) = kept.rect;
    let (w, h) = (w.max(least.0), h.max(least.1));
    if corner.is_none() || owner_at == kept.owner {
        return (x, y, w, h);
    }
    let (x, y) = filedlg_place::origin(corner, (w, h), work);
    (x, y, w, h)
}

/// Put `dialog` (made, its controls placed for its own size, not shown
/// yet) where the last one left it, when it can be sized (`sizable`) and
/// one left something: its controls follow its size (WM_SIZE). False
/// when it stays as it is.
pub(super) fn settle(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, owner: u32, sizable: bool) -> bool {
    let Some(kept) = left(ctx).filter(|_| sizable) else {
        return false;
    };
    let owner_at = filedlg_place::owner_at(ctx, owner);
    let (x, y, w, h) = {
        let shared = ctx.shared.borrow();
        let gui = &shared.gui;
        let Some(window) = gui.window(dialog) else {
            return false;
        };
        let corner = (owner != 0 && gui.window(owner).is_some()).then(|| user::client_screen_origin(gui, owner));
        place_kept(&kept, (window.width, window.height), corner, owner_at, user::work_area(gui))
    };
    user::set_window_pos(ctx, memory, dialog, 0, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    true
}

/// `dialog` (placed by `owner`, 0: none) closes: its rectangle is left
/// to the next one.
pub(super) fn closed(ctx: &ApiContext, dialog: u32, owner: u32) {
    let rect = place(ctx, dialog);
    if rect.2 > 0 && rect.3 > 0 {
        keep(ctx, &Place { rect, owner: filedlg_place::owner_at(ctx, owner) });
    }
}

#[cfg(test)]
#[path = "filedlg_sized_tests.rs"]
mod tests;
