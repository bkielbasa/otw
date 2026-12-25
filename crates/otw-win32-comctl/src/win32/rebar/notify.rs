//! The bar's notifications to its parent (RBN_*).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The window that gets the bar's notifications (Wine's
/// REBAR_GetNotifyParent): RB_SETPARENT's, else the parent; and the
/// bar's id.
pub(super) fn notify_target(ctx: &ApiContext, hwnd: u32) -> (u32, u32) {
    let given = with_rebar(ctx, hwnd, |r| r.notify);
    let (parent, id) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.parent, w.id)).unwrap_or((0, 0));
    (if given != 0 { given } else { parent }, id)
}

/// Send the bar's parent WM_NOTIFY with a structure of `size` bytes, its
/// NMHDR filled and the rest by `fill`; the answer.
pub(super) fn send_notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, size: u32, fill: impl FnOnce(&mut dyn GuestMemory, u32)) -> u32 {
    send_notify_reading(ctx, memory, hwnd, code, size, fill, |_, _| ()).map_or(0, |(result, ())| result)
}

/// `send_notify`, then `read` the structure as the parent left it
/// (None: nobody to tell).
pub(super) fn send_notify_reading<R>(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    code: u32,
    size: u32,
    fill: impl FnOnce(&mut dyn GuestMemory, u32),
    read: impl FnOnce(&mut dyn GuestMemory, u32) -> R,
) -> Option<(u32, R)> {
    let (parent, id) = notify_target(ctx, hwnd);
    if parent == 0 {
        return None;
    }
    let block = user::scratch(ctx, size);
    if block == 0 {
        return None;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let view = View::new(memory, &crate::win32::x64::NMHDR, block);
    view.set(memory, 0, hwnd);
    view.set(memory, 1, id);
    view.set(memory, 2, code);
    fill(memory, block);
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    let read = read(memory, block);
    user::free_scratch(ctx, block);
    Some((result, read))
}

/// An NMREBAR notification about band `band` (None: uBand -1), with
/// the wID, fStyle and lParam the program gave it (Wine's
/// REBAR_Notify_NMREBAR).
pub(super) fn notify_band(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, band: Option<usize>, code: u32) -> u32 {
    let info = band.and_then(|i| with_rebar(ctx, hwnd, |r| r.bands.get(i).cloned()));
    let size = NMREBAR.size(memory.ptr_size() == 8);
    send_notify(ctx, memory, hwnd, code, size, |memory, block| {
        let v = View::new(memory, &NMREBAR, block);
        let mut mask = 0;
        if let Some(b) = &info {
            if b.mask & RBBIM_ID != 0 {
                mask |= RBNM_ID;
                v.set(memory, 7, b.id);
            }
            if b.mask & RBBIM_LPARAM != 0 {
                mask |= RBNM_LPARAM;
                v.set_wide(memory, 8, b.lparam);
            }
            if b.mask & RBBIM_STYLE != 0 {
                mask |= RBNM_STYLE;
                v.set(memory, 6, b.style);
            }
        }
        v.set(memory, 4, mask);
        v.set(memory, 5, band.map_or(u32::MAX, |i| i as u32));
    })
}

/// A bare NMHDR notification.
pub(super) fn notify_plain(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32) -> u32 {
    let size = crate::win32::x64::NMHDR.size(memory.ptr_size() == 8);
    send_notify(ctx, memory, hwnd, code, size, |_, _| {})
}
