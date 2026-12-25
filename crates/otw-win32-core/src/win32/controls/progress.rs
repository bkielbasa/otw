//! The progress bar class.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::GuestMemoryAt;

// ── Progress bar ─────────────────────────────────────────────────────────

/// A progress bar's range and position (minimum, maximum, position, step),
/// kept in its window's extra bytes.
fn progress_state(ctx: &ApiContext, hwnd: u32) -> [i32; 4] {
    let shared = ctx.shared.borrow();
    let extra = shared.gui.window(hwnd).map(|w| w.extra.clone()).unwrap_or_default();
    let field = |i: usize| extra.get(i * 4..i * 4 + 4).map_or(0, |b| i32::from_le_bytes(b.try_into().unwrap()));
    let state = [field(0), field(1), field(2), field(3)];
    // A new bar: 0 to 100, steps of 10.
    if state == [0; 4] { [0, 100, 0, 10] } else { state }
}

fn set_progress_state(ctx: &ApiContext, hwnd: u32, state: [i32; 4]) {
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        w.extra.resize(16.max(w.extra.len()), 0);
        for (i, value) in state.iter().enumerate() {
            w.extra[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    redraw(ctx, hwnd);
}

pub(super) const PBS_VERTICAL: u32 = 0x04;

/// A progress bar's PBM_SETSTATE state: PBST_NORMAL (1), PBST_ERROR (2),
/// PBST_PAUSED (3).
fn progress_bar_state(ctx: &ApiContext, hwnd: u32) -> u32 {
    let shared = ctx.shared.borrow();
    let state = shared.gui.window(hwnd).and_then(|w| w.extra.get(16..20).map(|b| u32::from_le_bytes(b.try_into().unwrap()))).unwrap_or(0);
    if (1..=3).contains(&state) { state } else { 1 }
}

/// The filled part of a themed progress bar's content rectangle `inner`
/// for `pos` in `min..max`: from the left, or from the bottom when
/// vertical.
pub fn progress_fill(inner: Rect, vertical: bool, (min, max, pos): (i32, i32, i32)) -> Rect {
    let span = (max - min).max(1) as i64;
    let done = (pos - min).clamp(0, (max - min).max(0)) as i64;
    if vertical {
        let filled = (done * inner.height().max(0) as i64 / span) as i32;
        Rect::new(inner.left, inner.bottom - filled, inner.right, inner.bottom)
    } else {
        let filled = (done * inner.width().max(0) as i64 / span) as i32;
        Rect::new(inner.left, inner.top, inner.left + filled, inner.bottom)
    }
}

/// The progress bar (`msctls_progress32`): a range, a position in it, drawn
/// as the filled part of a sunken bar.
pub fn progress_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let [min, max, pos, step] = progress_state(ctx, hwnd);
    let clamp = |value: i32| value.clamp(min.min(max), max.max(min));
    match msg {
        // PBM_SETRANGE (16-bit bounds), PBM_SETRANGE32: the old range.
        0x0401 | 0x0406 => {
            let (low, high) = if msg == 0x0401 { ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32) } else { (wparam as i32, lparam as i32) };
            set_progress_state(ctx, hwnd, [low, high, pos.clamp(low.min(high), high.max(low)), step]);
            (min as u32 & 0xFFFF) | (max as u32) << 16
        }
        // PBM_SETPOS, PBM_DELTAPOS, PBM_STEPIT: the old position.
        0x0402 | 0x0403 | 0x0405 => {
            let new = match msg {
                0x0402 => wparam as i32,
                0x0403 => pos + wparam as i32,
                _ => {
                    let next = pos + step;
                    if next > max { min + (next - max) } else { next }
                }
            };
            set_progress_state(ctx, hwnd, [min, max, clamp(new), step]);
            pos as u32
        }
        // PBM_SETSTEP: the old step.
        0x0404 => {
            set_progress_state(ctx, hwnd, [min, max, pos, wparam as i32]);
            step as u32
        }
        // PBM_GETRANGE(low wanted?, PBRANGE*), PBM_GETPOS
        0x0407 => {
            // (The PBRANGE whole: a 64-bit program's may be above 4 GiB,
            // its low half anything, Round 20 of #2028.)
            let range = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            if range != 0 {
                let _ = memory.write_u32_at(range, min as u32);
                let _ = memory.write_u32_at(range + 4, max as u32);
            }
            (if wparam != 0 { min } else { max }) as u32
        }
        0x0408 => pos as u32,
        // PBM_SETBARCOLOR, PBM_SETBKCOLOR, PBM_SETMARQUEE: accepted (the
        // bar keeps the system's colours).
        0x0409 | 0x2001 | 0x040A => 0,
        // PBM_SETSTATE (normal, error, paused: the old state), PBM_GETSTATE.
        0x0410 => {
            let old = progress_bar_state(ctx, hwnd);
            if (1..=3).contains(&wparam) {
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                    w.extra.resize(20.max(w.extra.len()), 0);
                    w.extra[16..20].copy_from_slice(&wparam.to_le_bytes());
                }
                redraw(ctx, hwnd);
            }
            old
        }
        0x0411 => progress_bar_state(ctx, hwnd),
        WM_PAINT => {
            let ps = user::scratch(ctx, 80);
            let hdc = user::begin_paint(ctx, memory, hwnd, ps);
            let window = ctx.shared.borrow().gui.window(hwnd).cloned();
            if let (Some(window), true) = (&window, crate::win32::uxtheme::draws_themed(ctx, hwnd)) {
                // In a themed program the theme's bar (PP_BAR, PP_BARVERT
                // for PBS_VERTICAL) and, inside its content margins, the
                // filled part (PP_FILL, PP_FILLVERT from the bottom) in its
                // state: normal, error, paused (#488).
                let (width, height) = client_size(window);
                let vertical = window.style & PBS_VERTICAL != 0;
                let state = progress_bar_state(ctx, hwnd) as i32;
                with_client(ctx, hwnd, |p| {
                    use crate::win32::uxtheme::{draw, look::Class};
                    let bar = Rect::new(0, 0, width, height);
                    draw::part(p, Class::Progress, if vertical { 2 } else { 1 }, 1, bar);
                    let inner = crate::win32::uxtheme::content_rect(Class::Progress, if vertical { 2 } else { 1 }, 1, bar);
                    let fill = progress_fill(inner, vertical, (min, max, pos));
                    if fill.width() > 0 && fill.height() > 0 {
                        draw::part(p, Class::Progress, if vertical { 6 } else { 5 }, state, fill);
                    }
                });
            } else if let Some(window) = window {
                let (width, height) = client_size(&window);
                let span = (max - min).max(1) as i64;
                let filled = ((pos - min).max(0) as i64 * (width - 4).max(0) as i64 / span) as i32;
                with_client(ctx, hwnd, |p| {
                    let bar = Rect::new(0, 0, width, height);
                    p.fill(bar, sys_color(15));
                    p.sunken(bar);
                    // Blocks, as Windows draws them.
                    let block = ((height - 4) * 2 / 3).max(4);
                    let mut x = 2;
                    while x < 2 + filled {
                        let right = (x + block).min(2 + filled);
                        p.fill(Rect::new(x, 2, right, height - 2), sys_color(13));
                        x += block + 2;
                    }
                });
            }
            user::end_paint(ctx, hwnd, hdc);
            user::free_scratch(ctx, ps);
            0
        }
        WM_ERASEBKGND => 1,
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}
