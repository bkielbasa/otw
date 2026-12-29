//! The frame the DWM draws is not the program's to draw on (#2602).
//!
//! On Windows the DWM draws a top-level window's caption and sizing frame
//! over whatever the window's own surface has there: what a program draws
//! through a DC of the whole window (GetWindowDC) shows on its menu bar,
//! its scroll bars and its client area, not on the frame
//! (`scripts/windows-oracle/nc2602.c`, Windows Server 2025 and 2022, 32-
//! and 64-bit alike). OTW draws the frame into the window's surface, so
//! such a drawing is clipped off it instead. Audacity 4 fills a rectangle
//! of its client area's size at that DC's origin in its WM_ERASEBKGND,
//! which is over its dialogs' captions.
//!
//! The DWM leaves the frame to the program when the window has a region,
//! when DWMWA_NCRENDERING_POLICY turns it off, and when WM_NCPAINT is kept
//! from DefWindowProc. OTW sends a top-level window no WM_NCPAINT, so it
//! goes by WM_NCACTIVATE, which such a program has to keep to itself too
//! (DefWindowProc paints the caption for it): until DefWindowProc has had
//! one of the two, the drawing shows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::see_through::WS_EX_LAYERED;

/// DWMWA_NCRENDERING_POLICY, and its DWMNCRP_DISABLED.
pub const DWMWA_NCRENDERING_POLICY: u32 = 2;
const DWMNCRP_DISABLED: u32 = 1;

/// The part of `window` (its coordinates) that takes a program's drawing
/// through a DC of the whole window: what is inside the frame the DWM
/// draws. None: all of it, the frame is not the DWM's.
pub fn drawable(window: &GuestWindow) -> Option<Rect> {
    if window.style & WS_CHILD != 0 || !wide_frame(window.style) || !window.frame_by_dwm || window.dwm_frame_off {
        return None;
    }
    // (A frame the program took in WM_NCCALCSIZE, or a shape of its own.)
    if window.nc_override.is_some() || window.region.is_some() {
        return None;
    }
    // (UpdateLayeredWindow's picture is the whole window, frame and all;
    // SetLayeredWindowAttributes leaves the frame the DWM's.)
    if window.ex_style & WS_EX_LAYERED != 0 && window.layering.is_none_or(|layering| layering.flags == 0) {
        return None;
    }
    let frame = window.metrics.frame_width(window.style, window.ex_style);
    let caption = if window.style & WS_CAPTION == WS_CAPTION { window.metrics.caption_for(window.ex_style) } else { 0 };
    // (A client edge is the frame's; a static edge, one pixel around what
    // is inside, is not.)
    let edge = if window.ex_style & WS_EX_CLIENTEDGE != 0 {
        if window_fit(window).client_edge { 2 } else { 0 }
    } else if window.ex_style & WS_EX_STATICEDGE != 0 {
        -1
    } else {
        0
    };
    // (A menu bar is above the client edge, right under the caption.)
    let top = frame + caption + if has_menu_bar(window) { 0 } else { edge };
    let side = frame + edge;
    Some(Rect::new(side, top, (window.width - side).max(side), (window.height - side).max(top)))
}

/// Send WM_NCACTIVATE. The frame is the DWM's again once DefWindowProc
/// has it (`frame_by_dwm`); a program that keeps it draws its own.
pub(super) fn send_nc_activate(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, active: bool) {
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        window.frame_by_dwm = false;
    }
    send(ctx, memory, hwnd, WM_NCACTIVATE, u32::from(active), 0);
}

/// DwmSetWindowAttribute's DWMWA_NCRENDERING_POLICY (`policy`, a DWORD) of
/// a top-level window of this process: whether there is one.
pub fn set_nc_rendering(shared: &mut SharedState, hwnd: u32, policy: u32) -> bool {
    match shared.gui.window_mut(hwnd) {
        Some(window) if window.style & WS_CHILD == 0 => {
            window.dwm_frame_off = policy == DWMNCRP_DISABLED;
            window.nc_dirty = true;
            shared.gui.mark_dirty();
            true
        }
        _ => false,
    }
}
