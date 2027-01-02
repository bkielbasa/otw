//! The position's tooltip (TBS_TOOLTIPS): its tool, where it is put, and its notifications passed on to the parent.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

/// TOOLINFO's fields here.
const TI_FLAGS: usize = 1;
const TI_HWND: usize = 2;
const TI_ID: usize = 3;
const TI_TEXT: usize = 6;
/// The tool's flags as Windows gives them (#982, `track982.c`: "flags
/// 63"): TTF_IDISHWND | TTF_CENTERTIP | TTF_TRACK | 0x40. Its text is
/// LPSTR_TEXTCALLBACK: the trackbar answers TTN_GETDISPINFOW with the
/// position and puts the tip itself when it is shown (TTN_SHOW).
pub const TIP_FLAGS: u32 = 0x1 | 0x2 | 0x20 | 0x40;

/// A TTTOOLINFOW of the trackbar's tool (its text LPSTR_TEXTCALLBACK), for
/// `f`; the block is the program's memory for the call.
fn with_tool<R>(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, f: impl FnOnce(&mut dyn GuestMemory, u32) -> R) -> Option<R> {
    use crate::win32::tooltips::TOOLINFO;
    let x64 = memory.ptr_size() == 8;
    let size = TOOLINFO.size(x64);
    let block = user::scratch(ctx, size);
    if block == 0 {
        return None;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let view = View::new(memory, &TOOLINFO, block);
    // cbSize the largest the version takes: TTTOOLINFOW_V2_SIZE in
    // version 5, the whole one in 6, as the controls' own tools are sent
    // (tip1292.c, run 50901900965, #1292).
    let given = crate::win32::tooltips::max_size(ctx, x64);
    for (field, value) in [(0, given), (TI_FLAGS, TIP_FLAGS), (TI_HWND, hwnd), (TI_ID, hwnd)] {
        view.set(memory, field, value);
    }
    view.set_wide(memory, TI_TEXT, if x64 { u64::MAX } else { u64::from(u32::MAX) });
    let result = f(memory, block);
    user::free_scratch(ctx, block);
    Some(result)
}

/// TBS_TOOLTIPS' tooltip: a popup made for the trackbar (so owned by the
/// top-level window it is in), with the trackbar as its one tool. It
/// asks the trackbar WM_NOTIFYFORMAT: the program's window is asked by
/// the trackbar alone (#2240, nf2240.c).
pub(super) fn create_tip(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    // WS_POPUP; WS_EX_TOPMOST | WS_EX_TOOLWINDOW.
    let params = user::CreateParams { ex_style: 0x88, class: "tooltips_class32".into(), style: 0x8000_0000, parent: hwnd, wide: true, ..Default::default() };
    let tip = user::create_window(ctx, memory, params);
    if tip == 0 {
        return;
    }
    with_trackbar(ctx, hwnd, |t| t.tip = tip);
    with_tool(ctx, memory, hwnd, |memory, ti| user::send(ctx, memory, tip, crate::win32::tooltips::TTM_ADDTOOLW, 0, ti));
}

/// Show the tip (TTM_TRACKACTIVATE): it asks for its text and is put by
/// the trackbar at TTN_SHOW.
pub(super) fn activate_tip(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let tip = with_trackbar(ctx, hwnd, |t| t.tip);
    if exists(ctx, tip) {
        with_tool(ctx, memory, hwnd, |memory, ti| user::send(ctx, memory, tip, crate::win32::tooltips::TTM_TRACKACTIVATE, 1, ti));
    }
}

/// The thumb moved: TTM_TRACKPOSITION at the middle of its edge on the
/// tip's side, a pixel outside the control ("TTM_TRACKPOSITION 0 at
/// 325,219" for a thumb whose middle is at 325 in a trackbar whose top is
/// at 220); the tooltip asks for the text again and is put at TTN_SHOW.
pub(super) fn position_tip(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let size = client_size(ctx, hwnd);
    let (tip, side, vertical, thumb) = with_trackbar(ctx, hwnd, |t| (t.tip, t.tip_side, t.vertical(), t.thumb_rect(size)));
    if !exists(ctx, tip) {
        return;
    }
    let (x, y) = if vertical {
        (if side == TBTS_RIGHT { size.0 } else { -1 }, (thumb.top + thumb.bottom) / 2)
    } else {
        ((thumb.left + thumb.right) / 2, if side == TBTS_BOTTOM { size.1 } else { -1 })
    };
    let (sx, sy) = user::rtl::client_to_screen(&ctx.shared.borrow().gui, hwnd, x, y);
    user::send(ctx, memory, tip, crate::win32::tooltips::TTM_TRACKPOSITION, 0, (sx as u32 & 0xFFFF) | (sy as u32 & 0xFFFF) << 16);
}

/// TTN_SHOW: the tip put beside the thumb, on the tip's side: outside the
/// control's edge there, its middle at the thumb's.
fn place_tip(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let size = client_size(ctx, hwnd);
    let (tip, side, vertical, thumb) = with_trackbar(ctx, hwnd, |t| (t.tip, t.tip_side, t.vertical(), t.thumb_rect(size)));
    let Some((w, h)) = ctx.shared.borrow().gui.window(tip).map(|t| (t.width, t.height)) else { return };
    let (x, y) = if vertical {
        (if side == TBTS_RIGHT { size.0 } else { -w }, (thumb.top + thumb.bottom) / 2 - h / 2)
    } else {
        ((thumb.left + thumb.right) / 2 - w / 2, if side == TBTS_BOTTOM { size.1 } else { -h })
    };
    // The tip's left top on the screen: in a mirrored trackbar the client
    // point of its right.
    let flipped = mirrored(ctx, hwnd);
    let (sx, sy) = user::rtl::client_to_screen(&ctx.shared.borrow().gui, hwnd, if flipped { x + w } else { x }, y);
    // SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE.
    user::set_window_pos(ctx, memory, tip, 0, sx, sy, 0, 0, 0x1 | 0x4 | 0x10);
}

pub(super) fn hide_tip(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let tip = with_trackbar(ctx, hwnd, |t| t.tip);
    if exists(ctx, tip) {
        with_tool(ctx, memory, hwnd, |memory, ti| user::send(ctx, memory, tip, crate::win32::tooltips::TTM_TRACKACTIVATE, 0, ti));
    }
}

/// Its tooltip's notifications (#982, `track982.c`): TTN_GETDISPINFOW
/// answered with the position in szText ("lpszText szText \"50\""), then
/// passed on to the parent, which may write its own; TTN_SHOW puts the
/// tip, then goes on to the parent; TTN_POP goes on to it; so does the
/// tooltip's NM_CUSTOMDRAW (#1004, `track1004.c`, "tipdraw": the parent
/// gets it with wParam the trackbar, and whatever it answers the
/// trackbar answers 0). All answered 0. None from another window.
pub(super) fn tip_notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, wparam: u32, lparam: u32) -> Option<u32> {
    use crate::win32::tooltips::{DISPINFO_W, DI_SZTEXT, DI_TEXT, TTN_GETDISPINFOW, TTN_POP, TTN_SHOW};
    let (w_whole, at) = crate::win32::x64::relayed_params(ctx, WM_NOTIFY, wparam, lparam);
    if at == 0 {
        return None;
    }
    let (tip, parent, pos) = with_trackbar(ctx, hwnd, |t| (t.tip, t.notify, t.pos));
    let view = View::new_at(memory, &NMHDR, at);
    let (from, code) = (view.get32(memory, 0), view.get32(memory, 2));
    if tip == 0 || from != tip || !matches!(code, TTN_GETDISPINFOW | TTN_SHOW | TTN_POP | crate::win32::header::NM_CUSTOMDRAW) {
        return None;
    }
    match code {
        TTN_GETDISPINFOW => {
            let info = View::new_at(memory, &DISPINFO_W, at);
            let text = info.at_whole(DI_SZTEXT);
            let units: Vec<u8> = format!("{pos}").encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            let _ = memory.write_bytes_at(text, &units);
            info.set_wide(memory, DI_TEXT, text);
            // (To a parent that takes the A notifications the A one,
            // #2240.)
            if exists(ctx, parent) {
                crate::win32::tooltips::forward_dispinfo_at(ctx, memory, hwnd, parent, at);
            }
            return Some(0);
        }
        TTN_SHOW => place_tip(ctx, memory, hwnd),
        _ => {}
    }
    if exists(ctx, parent) {
        crate::win32::x64::with_whole(ctx, &[u64::from(WM_NOTIFY), w_whole, at], || {
            user::send(ctx, memory, parent, WM_NOTIFY, wparam, lparam);
        });
    }
    Some(0)
}
