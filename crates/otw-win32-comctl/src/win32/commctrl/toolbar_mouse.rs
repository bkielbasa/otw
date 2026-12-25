//! What a toolbar tells its parent of the mouse's buttons, as the
//! three-way comparison of the common controls found Windows' does in
//! both versions (#2222; `scripts/windows-oracle/tb2222.c`, run
//! 51830375876, Windows Server 2025, x64 and x86):
//!
//! - the left button down on a button: TBN_BEGINDRAG (NMTOOLBAR, iItem
//!   the command, the rest 0), then NM_LDOWN (NMMOUSE: dwItemSpec the
//!   command, pt where); off the buttons NM_LDOWN with -1; on a
//!   drop-down's part TBN_DROPDOWN, then NM_LDOWN;
//! - up again: after a press of a button NM_RELEASEDCAPTURE and
//!   TBN_ENDDRAG, then its WM_COMMAND, then NM_CLICK (-1 off the
//!   buttons, the command after a drop-down);
//! - the right button: nothing down, NM_RCLICK up (a disabled button's
//!   command too).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) const NM_CLICK: u32 = -2i32 as u32;
pub(super) const NM_RCLICK: u32 = -5i32 as u32;
pub(super) const NM_LDOWN: u32 = -20i32 as u32;
pub(super) const NM_RELEASEDCAPTURE: u32 = -16i32 as u32;
pub(super) const TBN_BEGINDRAG: u32 = -701i32 as u32;
pub(super) const TBN_ENDDRAG: u32 = -702i32 as u32;
pub(super) const TBN_DELETINGBUTTON: u32 = -715i32 as u32;

/// NMMOUSE: NMHDR, dwItemSpec, dwItemData, pt, dwHitInfo.
pub(super) const NMMOUSE: crate::win32::x64::Layout = {
    use crate::win32::x64::F::*;
    crate::win32::x64::Layout::new(&[P, P, D, AlignP, P, P, D, D, P])
};

/// The toolbar's parent's WM_NOTIFY in a zeroed block of `layout`, its
/// header filled and `fields` set; the answer.
fn tell(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, layout: &crate::win32::x64::Layout, code: u32, fields: &[(usize, u32)]) -> u32 {
    let (parent, id) = notify_parent(ctx, hwnd);
    tell_to(ctx, memory, (hwnd, parent, id), layout, code, fields, None)
}

/// The same to `parent`, from `hwnd` with its id; `wide` a
/// pointer-sized field set whole.
pub(super) fn tell_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, (hwnd, parent, id): (u32, u32, u32), layout: &crate::win32::x64::Layout, code: u32, fields: &[(usize, u32)], wide: Option<(usize, u64)>) -> u32 {
    if parent == 0 {
        return 0;
    }
    let size = layout.size(memory.ptr_size() == 8);
    let block = user::scratch(ctx, size);
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let view = crate::win32::x64::View::new(memory, layout, block);
    for (index, value) in [(0, hwnd), (1, id), (2, code)].iter().chain(fields) {
        view.set(memory, *index, *value);
    }
    if let Some((index, value)) = wide {
        view.set_wide(memory, index, value);
    }
    let answer = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    user::free_scratch(ctx, block);
    answer
}

/// NM_LDOWN, NM_CLICK, NM_RCLICK: the command (-1: none) and the point.
pub(super) fn tell_mouse(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, spec: i32, (x, y): (i32, i32)) {
    tell(ctx, memory, hwnd, &NMMOUSE, code, &[(4, spec as u32), (6, x as u32), (7, y as u32)]);
}

/// TBN_BEGINDRAG, TBN_ENDDRAG: the command alone.
pub(super) fn tell_drag(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, command: u32) {
    tell(ctx, memory, hwnd, &crate::win32::x64::NMTOOLBAR, code, &[(4, command)]);
}

/// TBN_DELETINGBUTTON before TB_DELETEBUTTON takes a button: iItem its
/// command, tbButton its image, command, state, style and data,
/// cchText 0 (tb2222.c, run 51832492557: "notify tb TBN_DELETINGBUTTON
/// item 12 rc 0 0 0 0 button id 12 image 2 state 4 style 0 data 402
/// text 0" before "tb TB_DELETEBUTTON 2 0 -> 1"; iString not printed,
/// left 0).
pub(super) fn tell_deleting(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, button: &Button) {
    let (parent, id) = notify_parent(ctx, hwnd);
    let fields = [(4, button.command), (6, button.image as u32), (7, button.command), (8, u32::from(button.state)), (9, u32::from(button.style))];
    tell_to(ctx, memory, (hwnd, parent, id), &crate::win32::x64::NMTOOLBAR, TBN_DELETINGBUTTON, &fields, Some((10, button.data)));
}

/// NM_RELEASEDCAPTURE: a plain NMHDR.
pub(super) fn tell_released(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    tell(ctx, memory, hwnd, &crate::win32::x64::NMHDR, NM_RELEASEDCAPTURE, &[]);
}

/// The command of the button at a point (-1: none, a separator's or a
/// hidden one's none either).
pub(super) fn command_at(ctx: &ApiContext, hwnd: u32, (x, y): (i32, i32)) -> i32 {
    let rects = rects(ctx, hwnd);
    with_toolbar(ctx, hwnd, |t| {
        rects
            .iter()
            .zip(&t.buttons)
            .find(|(r, b)| r.contains(x, y) && b.style & BTNS_SEP == 0 && b.state & TBSTATE_HIDDEN == 0)
            .map_or(-1, |(_, b)| b.command as i32)
    })
}

/// The point of a mouse message's lParam.
pub(super) fn point_of(lparam: u32) -> (i32, i32) {
    ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32)
}

/// WM_RBUTTONUP: NM_RCLICK with the button under it.
pub(super) fn right_up(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, lparam: u32) {
    let at = point_of(lparam);
    tell_mouse(ctx, memory, hwnd, NM_RCLICK, command_at(ctx, hwnd, at), at);
}

/// After WM_LBUTTONUP's own work: NM_CLICK if the button went down on
/// the toolbar.
pub(super) fn left_up_click(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, lparam: u32) {
    if let Some(spec) = with_toolbar(ctx, hwnd, |t| t.left_down.take()) {
        tell_mouse(ctx, memory, hwnd, NM_CLICK, spec, point_of(lparam));
    }
}
