//! The progress bar class.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use super::*;
use crate::win32::GuestMemoryAt;

// ── Progress bar ─────────────────────────────────────────────────────────

pub(super) const PBS_VERTICAL: u32 = 0x04;
const PBS_MARQUEE: u32 = 0x08;
const MARQUEE_TIMER: u64 = 1;
const DEFAULT_MARQUEE_MS: u32 = 30;
const THEMED_MARQUEE_STEP: i32 = 6;
const THEMED_MARQUEE_BLOCK: i32 = 120;
const UNTHEMED_MARQUEE_STEP: i32 = 8;
const UNTHEMED_MARQUEE_BLOCK: i32 = 40;

#[derive(Clone, Copy, Debug, Default)]
struct Marquee {
    on: bool,
    step: u32,
}

#[derive(Debug, Default)]
struct Marquees(BTreeMap<u32, Marquee>);

fn marquee_of(ctx: &ApiContext, hwnd: u32) -> Marquee {
    ctx.shared
        .borrow()
        .gui
        .ext
        .find::<Marquees>()
        .and_then(|m| m.0.get(&hwnd).copied())
        .unwrap_or_default()
}

fn with_marquee(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut Marquee)) {
    let mut shared = ctx.shared.borrow_mut();
    f(shared.gui.ext.get_mut::<Marquees>().0.entry(hwnd).or_default());
}

fn set_marquee_timer(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, ms: u32) {
    let interval = if ms == 0 { DEFAULT_MARQUEE_MS } else { ms.clamp(10, 0x7FFF_FFFF) };
    let thread = memory.current_thread();
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.timers.retain(|t| !(t.hwnd == hwnd && t.id == MARQUEE_TIMER));
    let due = shared.ticks() + u64::from(interval);
    shared.gui.timers.push(crate::win32::GuestTimer {
        hwnd,
        thread,
        id: MARQUEE_TIMER,
        interval,
        proc_va: 0,
        due,
    });
}

fn kill_marquee_timer(ctx: &ApiContext, hwnd: u32) {
    ctx.shared.borrow_mut().gui.timers.retain(|t| !(t.hwnd == hwnd && t.id == MARQUEE_TIMER));
}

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

/// The moving block of a themed `PBS_MARQUEE` bar (`marq2833.c`): 20
/// chunks of `TMT_PROGRESSCHUNKSIZE` (6 px = 120 px) entering from the
/// start by 6 px a tick, sliding past the end for one empty tick, then
/// starting again.
fn themed_marquee_fill(inner: Rect, vertical: bool, step: u32) -> Option<Rect> {
    let len = if vertical { inner.height() } else { inner.width() };
    if len <= 0 || inner.width() <= 0 || inner.height() <= 0 {
        return None;
    }
    let cycle = ((len + THEMED_MARQUEE_BLOCK + THEMED_MARQUEE_STEP - 1) / THEMED_MARQUEE_STEP).max(1) as u32;
    let k = (step % cycle) as i32;
    let head = (k + 1) * THEMED_MARQUEE_STEP;
    let start = (head - THEMED_MARQUEE_BLOCK).clamp(0, len);
    let end = head.clamp(0, len);
    if start >= end {
        return None;
    }
    Some(if vertical {
        Rect::new(inner.left, inner.bottom - end, inner.right, inner.bottom - start)
    } else {
        Rect::new(inner.left + start, inner.top, inner.left + end, inner.bottom)
    })
}

/// The moving band of an unthemed `PBS_MARQUEE` bar (`marq2833.c`,
/// `v6_unthemed`): up to five 8-pixel chunks (at most a third of a narrow
/// bar), stepping 8 px a tick and wrapping straight across the end back
/// to the start.
fn unthemed_marquee_fills(inner: Rect, vertical: bool, step: u32) -> [Option<Rect>; 2] {
    let len = if vertical { inner.height() } else { inner.width() };
    if len <= 0 || inner.width() <= 0 || inner.height() <= 0 {
        return [None, None];
    }
    let block = (len / 3).clamp(UNTHEMED_MARQUEE_STEP, UNTHEMED_MARQUEE_BLOCK).min(len) as u64;
    let len_u64 = len as u64;
    let head = (u64::from(step) + 1) * UNTHEMED_MARQUEE_STEP as u64;
    let span = |a: i32, b: i32| {
        (a < b).then(|| {
            if vertical {
                Rect::new(inner.left, inner.bottom - b, inner.right, inner.bottom - a)
            } else {
                Rect::new(inner.left + a, inner.top, inner.left + b, inner.bottom)
            }
        })
    };
    if head <= block {
        [span(0, head.min(len_u64) as i32), None]
    } else {
        let start = ((head - block) % len_u64) as i32;
        let end = start + block as i32;
        if end <= len {
            [span(start, end), None]
        } else {
            [span(0, end - len), span(start, len)]
        }
    }
}

/// The progress bar (`msctls_progress32`): a range, a position in it, drawn
/// as the filled part of a sunken bar (or, with `PBS_MARQUEE`, a block
/// driven along it by `PBM_SETMARQUEE`'s timer, #2833).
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
        // PBM_SETPOS, PBM_DELTAPOS, PBM_STEPIT: the old position (a
        // PBS_MARQUEE bar keeps its position at the low end).
        0x0402 | 0x0403 | 0x0405 => {
            if window_style(ctx, hwnd) & PBS_MARQUEE != 0 {
                set_progress_state(ctx, hwnd, [min, max, min, step]);
                return pos as u32;
            }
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
        // PBM_SETBARCOLOR, PBM_SETBKCOLOR: accepted (the bar keeps the
        // system's colours).
        0x0409 | 0x2001 => 0,
        // PBM_SETMARQUEE(on?, ms): always TRUE (1); starts or stops timer 1
        // when PBS_MARQUEE is on the window (30 ms for lParam == 0).
        0x040A => {
            if window_style(ctx, hwnd) & PBS_MARQUEE != 0 {
                if wparam != 0 {
                    with_marquee(ctx, hwnd, |m| *m = Marquee { on: true, step: 0 });
                    set_marquee_timer(ctx, memory, hwnd, lparam);
                } else {
                    with_marquee(ctx, hwnd, |m| m.on = false);
                    kill_marquee_timer(ctx, hwnd);
                }
                redraw(ctx, hwnd);
            }
            1
        }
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
        // WM_TIMER: timer 1 steps a running marquee.
        0x0113 if wparam == MARQUEE_TIMER as u32 => {
            if window_style(ctx, hwnd) & PBS_MARQUEE != 0 && marquee_of(ctx, hwnd).on {
                with_marquee(ctx, hwnd, |m| m.step = m.step.wrapping_add(1));
                redraw(ctx, hwnd);
            } else {
                kill_marquee_timer(ctx, hwnd);
            }
            0
        }
        // WM_STYLECHANGED: PBS_MARQUEE added resets pos to min; removed
        // stops the marquee timer.
        0x007D => {
            if wparam as i32 == -16 {
                let ss = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
                let (old_style, new_style) = if ss != 0 {
                    (memory.read_u32_at(ss).unwrap_or(0), memory.read_u32_at(ss + 4).unwrap_or_else(|| window_style(ctx, hwnd)))
                } else {
                    (0, window_style(ctx, hwnd))
                };
                if old_style & PBS_MARQUEE == 0 && new_style & PBS_MARQUEE != 0 {
                    set_progress_state(ctx, hwnd, [min, max, min, step]);
                } else if old_style & PBS_MARQUEE != 0 && new_style & PBS_MARQUEE == 0 {
                    ctx.shared.borrow_mut().gui.ext.get_mut::<Marquees>().0.remove(&hwnd);
                    kill_marquee_timer(ctx, hwnd);
                    redraw(ctx, hwnd);
                }
            }
            0
        }
        // WM_NCDESTROY
        0x0082 => {
            ctx.shared.borrow_mut().gui.ext.get_mut::<Marquees>().0.remove(&hwnd);
            kill_marquee_timer(ctx, hwnd);
            0
        }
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
                let marquee_style = window.style & PBS_MARQUEE != 0;
                let marquee = marquee_of(ctx, hwnd);
                let state = progress_bar_state(ctx, hwnd) as i32;
                with_client(ctx, hwnd, |p| {
                    use crate::win32::uxtheme::{draw, look::Class};
                    let bar = Rect::new(0, 0, width, height);
                    draw::part(p, Class::Progress, if vertical { 2 } else { 1 }, 1, bar);
                    let inner = crate::win32::uxtheme::content_rect(Class::Progress, if vertical { 2 } else { 1 }, 1, bar);
                    let fill = if marquee_style {
                        marquee.on.then(|| themed_marquee_fill(inner, vertical, marquee.step)).flatten()
                    } else {
                        Some(progress_fill(inner, vertical, (min, max, pos)))
                    };
                    if let Some(fill) = fill.filter(|f| f.width() > 0 && f.height() > 0) {
                        draw::part(p, Class::Progress, if vertical { 6 } else { 5 }, state, fill);
                    }
                });
            } else if let Some(window) = window {
                let (width, height) = client_size(&window);
                if window.style & PBS_MARQUEE != 0 {
                    let vertical = window.style & PBS_VERTICAL != 0;
                    let marquee = marquee_of(ctx, hwnd);
                    let color = match progress_bar_state(ctx, hwnd) {
                        2 => 0xFF_0000,
                        3 => 0xFF_FF00,
                        _ => sys_color(13),
                    };
                    with_client(ctx, hwnd, |p| {
                        let bar = Rect::new(0, 0, width, height);
                        p.fill(bar, sys_color(15));
                        p.sunken(bar);
                        let inner = Rect::new(2, 2, width - 2, height - 2);
                        for rect in unthemed_marquee_fills(inner, vertical, marquee.step).into_iter().flatten() {
                            p.fill(rect, color);
                        }
                    });
                } else {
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
            }
            user::end_paint(ctx, hwnd, hdc);
            user::free_scratch(ctx, ps);
            0
        }
        WM_ERASEBKGND => 1,
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
#[path = "progress_marquee_tests.rs"]
mod marquee_tests;
