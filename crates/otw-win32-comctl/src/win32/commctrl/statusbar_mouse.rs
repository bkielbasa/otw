//! What a status bar tells its parent that OTW's did not, as the
//! three-way comparison of the common controls found Windows' does in
//! both versions (#2222; `scripts/windows-oracle/sb2222.c`, run
//! 51830375876, Windows Server 2025, x64 and x86):
//!
//! - NM_CLICK at the left button's release, NM_RCLICK at the right's,
//!   NM_DBLCLK at WM_LBUTTONDBLCLK (nothing as a button goes down):
//!   NMMOUSE with dwItemSpec the part under the point, pt the point in
//!   the bar, dwItemData and dwHitInfo 0;
//! - SBN_SIMPLEMODECHANGE (a plain NMHDR) when SB_SIMPLE changes the
//!   mode, none when it does not; SB_SIMPLE answers 0.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) const NM_CLICK: u32 = -2i32 as u32;
pub(super) const NM_DBLCLK: u32 = -3i32 as u32;
pub(super) const NM_RCLICK: u32 = -5i32 as u32;
pub(super) const SBN_SIMPLEMODECHANGE: u32 = -880i32 as u32;

fn sender(ctx: &ApiContext, hwnd: u32) -> (u32, u32, u32) {
    let shared = ctx.shared.borrow();
    shared.gui.window(hwnd).map_or((hwnd, 0, 0), |w| (hwnd, w.parent, w.id))
}

/// The part whose rectangle holds `x` (the last when none does).
fn part_at(ctx: &ApiContext, hwnd: u32, x: i32) -> i32 {
    let rects = status_rects(ctx, hwnd);
    rects.iter().position(|r| x >= r.left && x < r.right).unwrap_or(rects.len().saturating_sub(1)) as i32
}

/// WM_LBUTTONUP, WM_RBUTTONUP, WM_LBUTTONDBLCLK: the parent told.
pub(super) fn mouse(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, lparam: u32) {
    let code = match msg {
        0x0202 => NM_CLICK,
        0x0205 => NM_RCLICK,
        0x0203 => NM_DBLCLK,
        _ => return,
    };
    let (x, y) = super::toolbar_mouse::point_of(lparam);
    let part = part_at(ctx, hwnd, x);
    super::toolbar_mouse::tell_to(ctx, memory, sender(ctx, hwnd), &super::toolbar_mouse::NMMOUSE, code, &[(4, part as u32), (6, x as u32), (7, y as u32)], None);
}

/// SB_SIMPLE(simple): the mode set, the parent told if it changed; 0.
pub(super) fn set_simple(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, simple: bool) -> u32 {
    let was = with_status(ctx, hwnd, |s| core::mem::replace(&mut s.simple, simple));
    if was != simple {
        super::toolbar_mouse::tell_to(ctx, memory, sender(ctx, hwnd), &crate::win32::x64::NMHDR, SBN_SIMPLEMODECHANGE, &[], None);
    }
    0
}
