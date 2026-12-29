//! Scrolling windows and scroll bars.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Scroll a window's client area by moving surface pixels and child
/// windows, invalidating what was uncovered.
pub(super) fn scroll_window(ctx: &ApiContext, hwnd: u32, dx: i32, dy: i32, rect: Option<Rect>) {
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    let Some(window) = shared.gui.window(hwnd).cloned() else {
        return;
    };
    // A mirrored window's rectangle is mirrored on its surface and its
    // content moves the other way there; its children's x (from its
    // right edge) moves as asked (#811).
    let child_dx = dx;
    let (dx, rect) = if rtl::mirrored(&window) {
        (-dx, rect.map(|r| rtl::client_rect_flip(&window, r.normalized())))
    } else {
        (dx, rect)
    };
    let (cw, ch) = client_size(&window);
    let area = rect
        .unwrap_or(Rect::new(0, 0, cw, ch))
        .intersect(&Rect::new(0, 0, cw, ch));
    if rect.is_none() {
        for child in children(&shared.gui, hwnd) {
            if let Some(child_window) = shared.gui.window_mut(child) {
                child_window.x += child_dx;
                child_window.y += dy;
            }
        }
    }
    if let Some((top, ox, oy, clip)) = dc_geometry(&shared.gui, hwnd, true) {
        if let Some(surface) = shared.gdi.surfaces.get_mut(&top) {
            let source = surface.clone();
            let dest = area.offset(dx, dy).intersect(&area).offset(ox, oy);
            let clip = clip.intersect_rect(&dest);
            for band in &clip.rects {
                for y in band.top..band.bottom {
                    for x in band.left..band.right {
                        if let Some(pixel) = source.get(x - dx, y - dy) {
                            surface.put(x, y, pixel);
                        }
                    }
                }
            }
            shared.gui.mark_dirty();
        }
    }
    // Invalidate the uncovered strips.
    let moved = area.offset(dx, dy).intersect(&area);
    let exposed = Region::from_rect(area).subtract_rect(&moved);
    for piece in exposed.rects {
        invalidate(&mut shared.gui, hwnd, Some(piece), true, false);
    }
    // Pending update regions move with the content.
    if let Some(w) = shared.gui.window_mut(hwnd) {
        w.update.offset(dx, dy);
    }
    if rect.is_none() {
        for child in children(&shared.gui, hwnd) {
            invalidate_all(&mut shared.gui, child);
        }
    }
    shared.gui.mark_dirty();
}

pub(super) fn scroll_api(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
    count: usize,
) -> Option<ApiOutcome> {
    // The outs and the SCROLLINFO whole: a 64-bit program's may be above
    // 4 GiB (#2028).
    let whole: Vec<u64> = (0..args.len()).map(|i| crate::win32::x64::whole_arg(ctx, args, i)).collect();
    if args[1] == SB_CTL {
        if let Some(answer) = super::scrollctl::call(ctx, memory, name, args, &whole) {
            return Some(ApiOutcome::new(answer, count));
        }
    }
    let is_ctl = args[1] == SB_CTL
        && ctx
            .shared
            .borrow()
            .gui
            .window(args[0])
            .map(|w| w.class.eq_ignore_ascii_case("ScrollBar"))
            .unwrap_or(false);
    bar_state(ctx, memory, name, args, &whole, is_ctl).map(|value| ApiOutcome::new(value, count))
}

/// The bar that is the window itself.
const SB_CTL: u32 = 2;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INVALID_WINDOW_HANDLE: u32 = 1400;
pub const ERROR_NO_SCROLLBARS: u32 = 1447;

/// SBM_SETSCROLLINFO and SBM_GETSCROLLINFO of the SCROLLBAR control
/// (`info`: the SCROLLINFO's address, whole; `redraw`: wParam). Setting
/// answers the position, the one before with SetScrollPos' own mask bit
/// (#2392, msg2392.c `scrollbar`: 3, then 9, for 9 and 11 set).
pub(in crate::win32) fn control_scroll_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, set: bool, redraw: u32, info: u64) -> u32 {
    use crate::win32::GuestMemoryAt;
    let args = [hwnd, SB_CTL, info as u32, redraw];
    let whole = [u64::from(hwnd), u64::from(SB_CTL), info, u64::from(redraw)];
    let name = if set { "SetScrollInfo" } else { "GetScrollInfo" };
    let previous = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.scroll[0].2 as u32);
    let mask = memory.read_u32_at(info + 4).unwrap_or(0);
    let answer = bar_state(ctx, memory, name, &args, &whole, true).unwrap_or(0);
    if set && mask & super::scrollctl::SIF_ANSWER_PREVIOUS != 0 {
        previous
    } else {
        answer
    }
}

/// What OTW keeps of a window's bars, and of a SCROLLBAR control's
/// (`is_ctl`), read or changed as the function says.
fn bar_state(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], whole: &[u64], is_ctl: bool) -> Option<u32> {
    use crate::win32::GuestMemoryAt;
    let ok = |value: u32| Some(value);
    let arg = |i: usize| whole[i];
    let hwnd = args[0];
    let bar = args[1];
    let index = if bar == 2 || is_ctl {
        0
    } else {
        bar.min(1) as usize
    };
    let redraw = |ctx: &ApiContext| {
        let mut shared = ctx.shared.borrow_mut();
        if is_ctl {
            invalidate(&mut shared.gui, hwnd, None, true, false);
        } else if let Some(w) = shared.gui.window_mut(hwnd) {
            w.nc_dirty = true;
            shared.gui.mark_dirty();
        }
    };
    match name {
        "SetScrollRange" => {
            if !is_ctl && bar > 1 {
                ctx.shared.borrow_mut().last_error = ERROR_INVALID_PARAMETER;
                return ok(0);
            }
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                if !is_ctl {
                    w.ensure_scroll_info();
                }
                let entry = &mut w.scroll[index];
                entry.0 = args[2] as i32;
                entry.1 = args[3] as i32;
                entry.2 = entry.2.clamp(entry.0, entry.1.max(entry.0));
            } else {
                if window_owner(ctx, hwnd).0 == 0 {
                    ctx.shared.borrow_mut().last_error = ERROR_INVALID_WINDOW_HANDLE;
                }
                return ok(0);
            }
            if args[4] != 0 {
                redraw(ctx);
            }
            // Win95 shows or hides standard bars when the range changes.
            if !is_ctl && bar != 2 {
                let show = args[3] as i32 > args[2] as i32;
                show_scroll_bar(ctx, memory, hwnd, bar, show);
            }
            ok(1)
        }
        "SetScrollPos" => {
            if !is_ctl && bar > 1 {
                ctx.shared.borrow_mut().last_error = ERROR_INVALID_PARAMETER;
                return ok(0);
            }
            let previous = {
                let mut shared = ctx.shared.borrow_mut();
                let Some(w) = shared.gui.window_mut(hwnd) else {
                    drop(shared);
                    if window_owner(ctx, hwnd).0 == 0 {
                        ctx.shared.borrow_mut().last_error = ERROR_INVALID_WINDOW_HANDLE;
                    }
                    return ok(0);
                };
                if !is_ctl {
                    w.ensure_scroll_info();
                }
                let entry = &mut w.scroll[index];
                let previous = entry.2;
                entry.2 = (args[2] as i32).clamp(entry.0, entry.1.max(entry.0));
                previous
            };
            if args[3] != 0 {
                redraw(ctx);
            }
            ok(previous as u32)
        }
        "GetScrollPos" => {
            if !is_ctl && bar > 1 {
                ctx.shared.borrow_mut().last_error = ERROR_INVALID_PARAMETER;
                return ok(0);
            }
            let found = {
                let shared = ctx.shared.borrow();
                match shared.gui.window(hwnd) {
                    Some(w) if is_ctl || w.scroll_info => Ok(w.scroll[index].2 as u32),
                    Some(_) => Err(Some(ERROR_NO_SCROLLBARS)),
                    None => Err(None),
                }
            };
            match found {
                Ok(pos) => ok(pos),
                Err(Some(err)) => {
                    ctx.shared.borrow_mut().last_error = err;
                    ok(0)
                }
                Err(None) => {
                    if window_owner(ctx, hwnd).0 == 0 {
                        ctx.shared.borrow_mut().last_error = ERROR_INVALID_WINDOW_HANDLE;
                    }
                    ok(0)
                }
            }
        }
        "GetScrollRange" => {
            if !is_ctl && bar > 1 {
                ctx.shared.borrow_mut().last_error = ERROR_INVALID_PARAMETER;
                return ok(0);
            }
            let Some((min, max)) = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(|w| if is_ctl || w.scroll_info { (w.scroll[index].0, w.scroll[index].1) } else { (0, 0) })
            else {
                if window_owner(ctx, hwnd).0 == 0 {
                    ctx.shared.borrow_mut().last_error = ERROR_INVALID_WINDOW_HANDLE;
                }
                return ok(0);
            };
            if arg(2) != 0 {
                let _ = memory.write_u32_at(arg(2), min as u32);
            }
            if arg(3) != 0 {
                let _ = memory.write_u32_at(arg(3), max as u32);
            }
            ok(1)
        }
        "ShowScrollBar" => {
            let show = args[2] != 0;
            if bar > 3 {
                ctx.shared.borrow_mut().last_error = ERROR_INVALID_PARAMETER;
                return ok(0);
            }
            if bar != 2 {
                let mut shared = ctx.shared.borrow_mut();
                let Some(w) = shared.gui.window_mut(hwnd) else {
                    drop(shared);
                    if window_owner(ctx, hwnd).0 == 0 {
                        ctx.shared.borrow_mut().last_error = ERROR_INVALID_WINDOW_HANDLE;
                    }
                    return ok(0);
                };
                // (Hidden, one or both, a bar keeps its range, page,
                // position and disabled arrows: `bars2012.c`, run
                // 52549077183, #2012.)
                if show {
                    w.ensure_scroll_info();
                }
            }
            if bar == 3 {
                show_scroll_bar(ctx, memory, hwnd, 0, show);
                show_scroll_bar(ctx, memory, hwnd, 1, show);
            } else if bar == 2 {
                show_window(ctx, memory, hwnd, if show { 5 } else { 0 });
            } else {
                show_scroll_bar(ctx, memory, hwnd, bar, show);
            }
            ok(1)
        }
        // EnableScrollBar(hwnd, bar, arrows): ESB_ENABLE_BOTH 0 enables
        // both arrows, ESB_DISABLE_LTUP 1 and ESB_DISABLE_RTDN 2 disable
        // one more (after one the other disables the bar), both 3;
        // SB_BOTH both bars. FALSE when nothing changes. A scroll bar
        // control with both disabled is a disabled window, and says 8
        // then. (#859: Windows Server 2022 and 2025, run 50364178613.)
        "EnableScrollBar" => {
            let arrows = (args[2] & 3) as u8;
            let (changed, enable) = {
                let mut shared = ctx.shared.borrow_mut();
                let Some(w) = shared.gui.window_mut(hwnd) else {
                    drop(shared);
                    if window_owner(ctx, hwnd).0 == 0 {
                        ctx.shared.borrow_mut().last_error = ERROR_INVALID_WINDOW_HANDLE;
                    }
                    return ok(0);
                };
                if !is_ctl && arrows != 0 {
                    w.ensure_scroll_info();
                }
                let bars: &[usize] = if bar == 3 && !is_ctl { &[0, 1] } else { core::slice::from_ref(&index) };
                let mut changed = false;
                if is_ctl || w.scroll_info {
                    for &i in bars {
                        let now = enable_scroll_bar_arrows(w.scroll_disabled[i], arrows);
                        changed |= w.scroll_disabled[i] != now;
                        w.scroll_disabled[i] = now;
                    }
                }
                let disable = w.scroll_disabled[0] == ESB_DISABLE_BOTH;
                (changed, (is_ctl && changed && w.disabled != disable).then_some(!disable))
            };
            if let Some(enable) = enable {
                enable_window(ctx, memory, hwnd, enable);
            }
            if changed {
                redraw(ctx);
            }
            ok(if enable == Some(false) { 8 } else { changed as u32 })
        }
        "SetScrollInfo" => {
            let info = arg(2);
            if info == 0 || (!is_ctl && bar > 1) {
                ctx.shared.borrow_mut().last_error = ERROR_INVALID_PARAMETER;
                return ok(0);
            }
            let mask = memory.read_u32_at(info + 4).unwrap_or(0);
            let min = memory.read_u32_at(info + 8).unwrap_or(0) as i32;
            let max = memory.read_u32_at(info + 12).unwrap_or(0) as i32;
            let page = memory.read_u32_at(info + 16).unwrap_or(0);
            let pos = memory.read_u32_at(info + 20).unwrap_or(0) as i32;
            let position = {
                let mut shared = ctx.shared.borrow_mut();
                let Some(w) = shared.gui.window_mut(hwnd) else {
                    drop(shared);
                    if window_owner(ctx, hwnd).0 == 0 {
                        ctx.shared.borrow_mut().last_error = ERROR_INVALID_WINDOW_HANDLE;
                    }
                    return ok(0);
                };
                if !is_ctl {
                    w.ensure_scroll_info();
                }
                let entry = &mut w.scroll[index];
                if mask & 0x1 != 0 {
                    entry.0 = min;
                    entry.1 = max;
                }
                if mask & 0x2 != 0 {
                    entry.3 = page;
                }
                if mask & 0x4 != 0 {
                    entry.2 = pos;
                }
                // (The last position is a page short of the range's end:
                // a bar at 20 given 0..5 with a page of 10 is at 0, and
                // still there when it is given 0..100 again. #859: run
                // 50364178613.)
                *entry = (entry.0, entry.1, scroll_position(entry.0, entry.1, entry.3, entry.2), entry.3);
                entry.2
            };
            if !is_ctl && bar != 2 && mask & 0x3 != 0 {
                let (min, max, _, page) = ctx
                    .shared
                    .borrow()
                    .gui
                    .window(hwnd)
                    .map(|w| w.scroll[index])
                    .unwrap_or((0, 0, 0, 0));
                let needed = if page > 0 {
                    max - min + 1 > page as i32
                } else {
                    max > min
                };
                // SIF_DISABLENOSCROLL keeps an unneeded bar visible,
                // disabled, and enables it again once there is something
                // to scroll (#859, run 50364178613).
                if mask & 0x8 != 0 {
                    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                        w.scroll_disabled[index] = if needed { 0 } else { ESB_DISABLE_BOTH };
                    }
                }
                show_scroll_bar(ctx, memory, hwnd, bar, needed || mask & 0x8 != 0);
            }
            if args[3] != 0 {
                redraw(ctx);
            }
            ok(position as u32)
        }
        "GetScrollInfo" => {
            let info = arg(2);
            if info == 0 || (!is_ctl && bar > 1) {
                ctx.shared.borrow_mut().last_error = ERROR_INVALID_PARAMETER;
                return ok(0);
            }
            let found = {
                let shared = ctx.shared.borrow();
                match shared.gui.window(hwnd) {
                    Some(w) if is_ctl || w.scroll_info => Ok((w.scroll[index], if is_ctl { None } else { w.scroll_track[index] })),
                    Some(_) => Err(Some(ERROR_NO_SCROLLBARS)),
                    None => Err(None),
                }
            };
            let ((min, max, pos, page), track) = match found {
                Ok(v) => v,
                Err(Some(err)) => {
                    ctx.shared.borrow_mut().last_error = err;
                    return ok(0);
                }
                Err(None) => {
                    if window_owner(ctx, hwnd).0 == 0 {
                        ctx.shared.borrow_mut().last_error = ERROR_INVALID_WINDOW_HANDLE;
                    }
                    return ok(0);
                }
            };
            let values = [min as u32, max as u32, page, pos as u32, track.unwrap_or(pos) as u32];
            for (offset, value) in values.iter().enumerate() {
                let _ = memory.write_u32_at(info + 8 + offset as u64 * 4, *value);
            }
            ok(1)
        }
        _ => None,
    }
}

pub fn show_scroll_bar(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    bar: u32,
    show: bool,
) {
    let bit = if bar == 1 { WS_VSCROLL } else { WS_HSCROLL };
    let changed = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(w) = shared.gui.window_mut(hwnd) else {
            return;
        };
        let had = w.style & bit != 0;
        if had == show {
            false
        } else {
            if show {
                w.style |= bit;
            } else {
                w.style &= !bit;
            }
            true
        }
    };
    if changed {
        // The client area changed size: behave like SWP_FRAMECHANGED.
        set_window_pos(
            ctx,
            memory,
            hwnd,
            0,
            0,
            0,
            0,
            0,
            0x1 | 0x2 | 0x4 | 0x10 | 0x20,
        );
    }
}
