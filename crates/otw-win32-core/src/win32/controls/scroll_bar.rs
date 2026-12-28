//! The SCROLLBAR control.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::GuestMemoryAt;

// ── Scroll bar control ───────────────────────────────────────────────────

pub(super) fn scrollbar_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    let vertical = window_style(ctx, hwnd) & 0x1 != 0;
    match msg {
        WM_PAINT => {
            let ps = user::scratch(ctx, 80);
            let hdc = user::begin_paint(ctx, memory, hwnd, ps);
            // The control asks its parent WM_CTLCOLORSCROLLBAR (a
            // window's own bars ask nobody); a brush the parent chose
            // fills the track beside the thumb (#2245, scroll2252).
            let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
            let brush = if parent != 0 { send(ctx, memory, parent, user::WM_CTLCOLORSCROLLBAR, hdc, hwnd) } else { 0 };
            let own = user::bar_colours::own_brush(ctx, brush).then(|| {
                let shared = ctx.shared.borrow();
                let attrs = shared.gdi.dcs.get(&hdc).map(|dc| dc.attrs.clone()).unwrap_or_default();
                shared.gdi.fill_of(&attrs, brush)
            });
            let window = ctx.shared.borrow().gui.window(hwnd).cloned();
            if let Some(window) = window {
                let (cw, ch) = client_size(&window);
                let (min, max, pos, page) = window.scroll[0];
                // (A size box, SBS_SIZEBOX or SBS_SIZEGRIP, is the corner
                // between two bars with its grip: #859.)
                let size_box = window.style & (user::scrollinfo::SBS_SIZEBOX | user::scrollinfo::SBS_SIZEGRIP) != 0;
                // (Light, or dark for a control that asked for it: #2252.)
                let bars = user::bar_colours::of(&ctx.shared.borrow(), hwnd);
                with_client(ctx, hwnd, |p| {
                    if size_box {
                        let area = Rect::new(0, 0, cw, ch);
                        p.fill(area, bars.scroll_track);
                        crate::win32::theme::size_grip(p, area, bars.text_dim);
                    } else {
                        user::bar_colours::draw(p, bars, Rect::new(0, 0, cw, ch), vertical, window.metrics.scroll_arrow(), (min, max, pos, page), window.scroll_disabled[0])
                    }
                });
                if let Some(fill) = own.filter(|_| !size_box) {
                    let length = if vertical { ch } else { cw };
                    for (from, to) in user::bar_colours::track_beside_thumb(length, window.metrics.scroll_arrow(), (min, max, pos, page), window.scroll_disabled[0]) {
                        if to <= from {
                            continue;
                        }
                        gdi::with_dc(ctx, memory, hdc, |target, dctx| {
                            let device = if vertical { dctx.rect(0, from, cw, to) } else { dctx.rect(from, 0, to, ch) };
                            target.fill_rect(device, &fill, gfx::R2_COPYPEN, dctx.brush_origin(), dctx.mono);
                        });
                    }
                }
            }
            user::end_paint(ctx, hwnd, hdc);
            user::free_scratch(ctx, ps);
            0
        }
        WM_ERASEBKGND => 1,
        // The SCROLLINFO's address whole (a 64-bit program's own, #2392).
        user::scrollctl::SBM_SETSCROLLINFO | user::scrollctl::SBM_GETSCROLLINFO => {
            let info = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            if info == 0 {
                return 0;
            }
            user::control_scroll_info(ctx, memory, hwnd, msg == user::scrollctl::SBM_SETSCROLLINFO, wparam, info)
        }
        0x00E0 | 0x00E1 | 0x00E2 | 0x00E3 | 0x00E6 => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(w) = shared.gui.window_mut(hwnd) else {
                return 0;
            };
            let entry = &mut w.scroll[0];
            let result = match msg {
                0x00E0 => {
                    let previous = entry.2;
                    entry.2 = (wparam as i32).clamp(entry.0, entry.1.max(entry.0));
                    previous as u32
                }
                0x00E1 => entry.2 as u32,
                0x00E2 | 0x00E6 => {
                    entry.0 = wparam as i32;
                    entry.1 = lparam as i32;
                    entry.2 = entry.2.clamp(entry.0, entry.1.max(entry.0));
                    0
                }
                _ => {
                    let (min, max) = (entry.0, entry.1);
                    drop(shared);
                    // SBM_GETRANGE: the two LPINTs whole (a 64-bit
                    // program's may be above 4 GiB, Round 20 of #2028).
                    let (low, high) = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam);
                    if low != 0 {
                        let _ = memory.write_u32_at(low, min as u32);
                    }
                    if high != 0 {
                        let _ = memory.write_u32_at(high, max as u32);
                    }
                    return 0;
                }
            };
            drop(shared);
            redraw(ctx, hwnd);
            result
        }
        WM_LBUTTONDOWN => {
            let (parent, window) = {
                let shared = ctx.shared.borrow();
                let Some(w) = shared.gui.window(hwnd) else {
                    return 0;
                };
                (w.parent, w.clone())
            };
            let (cw, ch) = client_size(&window);
            let length = if vertical { ch } else { cw };
            let along = if vertical { hi(lparam) } else { lo(lparam) };
            let (min, max, pos, page) = window.scroll[0];
            let arrow = window.metrics.scroll_arrow().min(length / 2);
            // (An arrow EnableScrollBar disabled scrolls nothing, #859.)
            let disabled = window.scroll_disabled[0];
            if disabled == user::ESB_DISABLE_BOTH || (along < arrow && disabled & 1 != 0) || (along >= length - arrow && disabled & 2 != 0) {
                return 0;
            }
            let code = if along < arrow {
                0
            } else if along >= length - arrow {
                1
            } else if let Some((start, _)) = user::scroll_thumb(length, window.metrics.scroll_arrow(), min, max, pos, page) {
                if along < start {
                    2
                } else {
                    3
                }
            } else {
                return 0;
            };
            let message = if vertical {
                user::WM_VSCROLL
            } else {
                user::WM_HSCROLL
            };
            // (The bar has the mouse while it is held, and lets it go
            // before SB_ENDSCROLL, #940, run 50496517569.)
            user::set_capture(ctx, memory, hwnd);
            send(ctx, memory, parent, message, code, hwnd);
            user::release_held_capture(ctx, memory, hwnd);
            send(ctx, memory, parent, message, 8, hwnd);
            0
        }
        _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}
