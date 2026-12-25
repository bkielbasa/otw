//! DefWindowProc's WM_PRINT (#2217).
//!
//! A program that double-buffers a control paints it with WM_PRINT into a
//! memory DC. Notepad++'s status bar, tab bar and rebar do so from their
//! subclass procedures (BeginPaint, CreateCompatibleBitmap, WM_PRINT with
//! PRF_CLIENT | PRF_ERASEBKGND to the window itself, BitBlt, EndPaint); a
//! control that does not answer WM_PRINT (comctl32's status bar, tab
//! control and rebar pass it to DefWindowProc) is painted by what
//! DefWindowProc sends it. OTW's DefWindowProc answered 0 and sent
//! nothing, so with a native comctl32 (native DLL diagnosis) those
//! windows were the memory bitmap's black.
//!
//! Measured on Windows Server 2025 (`scripts/windows-oracle/print2217.c`,
//! run 51832522563, kept as `testdata/print2217-windows.txt`, replayed by
//! `print_msg_tests.rs`):
//!
//! - DefWindowProc(WM_PRINT) answers 1, also for flags 0; with
//!   PRF_CHECKVISIBLE and the window hidden 0 and nothing sent (hidden
//!   without the flag: printed all the same).
//! - PRF_CLIENT: WM_ERASEBKGND (wParam the DC, lParam 0) first if
//!   PRF_ERASEBKGND is there too, then WM_PRINTCLIENT (wParam the DC,
//!   lParam the flags as given), both with the DC's clip box the client
//!   area at the DC's 0,0 (not moved by the frame, the viewport left).
//!   PRF_ERASEBKGND without PRF_CLIENT sends nothing.
//!
//! Not done (follow-up): PRF_NONCLIENT (Windows draws the frame into the
//! DC itself, sending no WM_NCPAINT), PRF_CHILDREN (each visible child is
//! sent WM_PRINT with PRF_NONCLIENT | PRF_ERASEBKGND | PRF_CLIENT added,
//! drawn at its place) and PRF_OWNED.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub const WM_PRINT: u32 = 0x0317;
pub const WM_PRINTCLIENT: u32 = 0x0318;
pub const PRF_CHECKVISIBLE: u32 = 0x1;
pub const PRF_ERASEBKGND: u32 = 0x8;
pub const PRF_CLIENT: u32 = 0x4;

/// DefWindowProc's answer to WM_PRINT, None for any other message.
pub fn def_window_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, hdc: u32, flags: u32) -> Option<u32> {
    (msg == WM_PRINT).then(|| print(ctx, memory, hwnd, hdc, flags))
}

fn print(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32, flags: u32) -> u32 {
    let size = {
        let shared = ctx.shared.borrow();
        if flags & PRF_CHECKVISIBLE != 0 && !is_visible_chain(&shared.gui, hwnd) {
            return 0;
        }
        shared.gui.window(hwnd).map(client_size)
    };
    let Some((width, height)) = size else {
        return 0;
    };
    if flags & PRF_CLIENT != 0 {
        let gdi = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| {
            crate::win32::gdi::dispatch(ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).map_or(0, |o| o.value)
        };
        let saved = gdi(memory, "SaveDC", &[hdc]);
        gdi(memory, "IntersectClipRect", &[hdc, 0, 0, width as u32, height as u32]);
        if flags & PRF_ERASEBKGND != 0 {
            send(ctx, memory, hwnd, WM_ERASEBKGND, hdc, 0);
        }
        send(ctx, memory, hwnd, WM_PRINTCLIENT, hdc, flags);
        if saved != 0 {
            gdi(memory, "RestoreDC", &[hdc, saved]);
        }
    }
    1
}

#[cfg(test)]
#[path = "print_msg_tests.rs"]
mod tests;
