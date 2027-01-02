//! DefWindowProc.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
#[allow(unused_imports)]
use crate::win32::GuestMemoryAt;

// ── DefWindowProc ────────────────────────────────────────────────────────

pub fn def_window_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    if let Some(result) = crate::win32::kbdapi::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam) {
        return result;
    }
    // WM_SETICON and WM_GETICON: the window's own icons (#870).
    if let Some(result) = crate::win32::icon::def_window_proc(ctx, hwnd, msg, wparam, lparam) {
        return result;
    }
    // WM_PRINT: WM_ERASEBKGND and WM_PRINTCLIENT as its flags ask (#2217).
    if let Some(result) = super::print_msg::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam) {
        return result;
    }
    // A mouse's pointer message: its mouse message next (#1612).
    if let Some(result) = crate::win32::rawinput::pointer::def_window_proc(ctx, memory.current_thread(), msg, wparam) {
        return result;
    }
    match msg {
        // WM_SETREDRAW: the style's WS_VISIBLE, taken or given (#2303).
        WM_SETREDRAW => super::redraw::set_redraw(ctx, hwnd, wparam != 0),
        // WM_NOTIFYFORMAT, NF_QUERY: as the window was made
        // (CreateWindowExA or W), whatever its procedure; 0 for NF_REQUERY
        // and the rest (#2240, `controls::notify_format`). A tooltip asks
        // its tools' windows (#729), a control its parent.
        0x0055 => {
            use crate::win32::notify_format::{default_answer, NF_QUERY};
            if lparam == NF_QUERY { default_answer(ctx, hwnd) } else { 0 }
        }
        WM_NCCREATE => {
            // (The CREATESTRUCT whole too: CreateWindowEx's is OTW's, but a
            // 64-bit program's DefWindowProc may be given one of its own
            // above 4 GiB, #2028.)
            let lparam = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            if lparam != 0 {
                // (lpszName whole: a 64-bit program's may be above 4 GiB,
                // #2063.)
                let title_va = crate::win32::x64::View::new_at(memory, &crate::win32::x64::CREATESTRUCT, lparam).get(memory, 9);
                // (A template's window has its text already: its name
                // there is OTW's, an ordinal maybe, #2261.)
                if title_va >= 0x10000 && super::create_names::template_name(memory, title_va).is_none() {
                    // (CreateWindowExW's title whole, #677.)
                    let title = crate::win32::read_cstr_at(memory, title_va);
                    let units = crate::win32::unicode::text_units(ctx, &title);
                    let mut shared = ctx.shared.borrow_mut();
                    if let Some(window) = shared.gui.window_mut(hwnd) {
                        window.title = String::from_utf16_lossy(&units);
                        if window.style & WS_CHILD == 0 {
                            crate::win32::kobj::with(|k| k.set_top_level_title(hwnd, &window.title));
                        }
                    }
                }
            }
            1
        }
        WM_NCCALCSIZE => {
            // The standard frame: the proposed window rectangle less the
            // borders, caption and menu bar (wParam FALSE: lParam is that
            // rectangle; TRUE: an NCCALCSIZE_PARAMS that starts with it).
            // (The RECT or NCCALCSIZE_PARAMS whole: a 64-bit program's
            // own SendMessage may give one above 4 GiB, #2082.)
            let lparam = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            if lparam != 0 {
                // Fitted to the proposed rectangle's size, its right and
                // bottom not before its left and top (#1018).
                let window = ctx.shared.borrow().gui.window(hwnd).cloned();
                if let (Some(window), Some(rect)) = (window, memory.read_bytes_at(lparam, 16)) {
                    let v: Vec<i32> = rect.chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
                    let (l, t, r, b) = window_fit(&GuestWindow { width: v[2] - v[0], height: v[3] - v[1], ..window }).insets;
                    let (left, top) = (v[0] + l, v[1] + t);
                    let mut out = Vec::new();
                    for value in [left, top, (v[2] - r).max(left), (v[3] - b).max(top)] {
                        out.extend_from_slice(&value.to_le_bytes());
                    }
                    let _ = memory.write_bytes_at(lparam, &out);
                }
            }
            0
        }
        WM_NCHITTEST => {
            let shared = ctx.shared.borrow();
            let Some(window) = shared.gui.window(hwnd) else {
                return HTNOWHERE as u32;
            };
            let (wx, wy) = window_screen_origin(&shared.gui, hwnd);
            nc_hit_test(window, lo(lparam) - wx, hi(lparam) - wy) as u32
        }
        WM_NCPAINT => {
            let mut shared = ctx.shared.borrow_mut();
            if let Some(window) = shared.gui.window_mut(hwnd) {
                window.frame_by_dwm = true;
            }
            paint_nc(&mut shared, hwnd);
            0
        }
        WM_NCACTIVATE => {
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                window.nc_dirty = true;
                window.frame_by_dwm = true;
            }
            let mut shared = ctx.shared.borrow_mut();
            if shared.gui.window(hwnd).is_some() {
                shared.gui.window_mut(hwnd).unwrap().nc_dirty = false;
                paint_nc(&mut shared, hwnd);
            }
            1
        }
        WM_ERASEBKGND => {
            let background = {
                let shared = ctx.shared.borrow();
                let class = shared
                    .gui
                    .window(hwnd)
                    .map(|w| w.class.clone())
                    .unwrap_or_default();
                shared
                    .gui
                    .classes
                    .iter()
                    .find(|c| c.name.eq_ignore_ascii_case(&class))
                    .map(|c| c.background)
                    .unwrap_or(0)
            };
            if background == 0 {
                return 0;
            }
            let brush = if background <= 31 {
                SYSBRUSH_BASE + (background - 1) * 4
            } else {
                background
            };
            fill_client(ctx, memory, wparam, hwnd, brush);
            1
        }
        WM_PAINT => {
            let ps = scratch(ctx, 80);
            let hdc = begin_paint(ctx, memory, hwnd, ps);
            end_paint(ctx, hwnd, hdc);
            free_scratch(ctx, ps);
            0
        }
        WM_CLOSE => {
            if !destroy_refused(ctx, memory, hwnd) {
                destroy_window(ctx, memory, hwnd);
            }
            0
        }
        WM_SETTEXT => {
            // (A W caller's text whole, #677; at its whole address, a
            // 64-bit program's may be above 4 GiB, #2076.)
            let text = crate::win32::read_cstr_at(memory, crate::win32::x64::message_lparam(ctx, msg, wparam, lparam));
            let title = String::from_utf16_lossy(&crate::win32::unicode::text_units(ctx, &text));
            if std::env::var_os("OTW_TRACE_TITLES").is_some() {
                eprintln!("[title] {hwnd:#x} {title}");
            }
            let mut shared = ctx.shared.borrow_mut();
            if let Some(window) = shared.gui.window_mut(hwnd) {
                window.title = title;
                window.nc_dirty = true;
                if window.style & WS_CHILD == 0 {
                    crate::win32::kobj::with(|k| k.set_top_level_title(hwnd, &window.title));
                }
            }
            shared.gui.mark_dirty();
            1
        }
        WM_GETTEXT => {
            let units = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(|w| crate::win32::unicode::title_units(&w.title))
                .unwrap_or_default();
            if wparam == 0 {
                return 0;
            }
            let mut units = units;
            units.truncate(wparam as usize - 1);
            // (Best fit for what the code page lacks, #707.)
            let title = crate::win32::unicode::fit_per_unit(&units);
            let _ = crate::win32::write_cstr_at(memory, crate::win32::x64::message_lparam(ctx, msg, wparam, lparam), &title);
            // (The UTF-16 title for a W caller, #677.)
            crate::win32::unicode::wide_reply(ctx, &title, &units);
            title.len() as u32
        }
        WM_GETTEXTLENGTH => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| crate::win32::unicode::string_to_ansi(&w.title).len() as u32)
            .unwrap_or(0),
        WM_SETFONT => {
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                window.font = wparam;
            }
            0
        }
        WM_GETFONT => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.font)
            .unwrap_or(0),
        WM_MOUSEACTIVATE => {
            let parent = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .filter(|w| w.style & WS_CHILD != 0)
                .map(|w| w.parent)
                .unwrap_or(0);
            if parent != 0 {
                let result = send(ctx, memory, parent, WM_MOUSEACTIVATE, wparam, lparam);
                if result != 0 {
                    return result;
                }
            }
            1 // MA_ACTIVATE
        }
        WM_SETCURSOR => {
            let parent = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .filter(|w| w.style & WS_CHILD != 0)
                .map(|w| w.parent)
                .unwrap_or(0);
            if parent != 0 && send(ctx, memory, parent, WM_SETCURSOR, wparam, lparam) != 0 {
                return 1;
            }
            let set = default_set_cursor(&mut ctx.shared.borrow_mut().gui, hwnd, lo(lparam));
            // A class cursor the program made or loaded shows its image
            // (#709).
            let handle = ctx.shared.borrow().gui.shown.cursor_handle();
            if let Some(image) = cursor_image(ctx, handle) {
                ctx.shared.borrow().gui.shown.set_cursor_image(handle, Some(image));
            }
            set as u32
        }
        WM_ACTIVATE => {
            if lo(wparam) != 0 && hi(wparam) == 0 {
                let focus = ctx.shared.borrow().gui.focus_hwnd;
                let inside = focus == hwnd || is_descendant(&ctx.shared.borrow().gui, focus, hwnd);
                if !inside {
                    set_focus(ctx, memory, hwnd);
                }
            }
            0
        }
        // WM_CANCELMODE: the window lets the mouse go (#940); a menu it
        // owns ends first (#2368).
        WM_CANCELMODE => {
            crate::win32::dlls::registry::menu().end_for_cancel(ctx, &mut *memory, hwnd);
            release_held_capture(ctx, memory, hwnd);
            0
        }
        // The size asked for, held between the window's track sizes
        // (#925, above).
        WM_WINDOWPOSCHANGING => {
            // (The WINDOWPOS whole, #2082.)
            let lparam = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            if lparam != 0 {
                let view = crate::win32::x64::View::new_at(memory, &crate::win32::x64::WINDOWPOS, lparam);
                if view.get32(memory, 6) & 0x1 == 0 {
                    let least = ctx.shared.borrow().gui.window(hwnd).map(least_size_of);
                    // (An MDI child's icon is asked, but keeps its size,
                    // mdi1057, #1057.)
                    let icon = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.minimized && w.ex_style & super::mdi::WS_EX_MDICHILD != 0);
                    if let (Some(least), Some((min, max)), false) = (least, ask_min_max(ctx, memory, hwnd), icon) {
                        let asked = (view.get32(memory, 4) as i32, view.get32(memory, 5) as i32);
                        let held = held_size(asked, min, max, least);
                        view.set(memory, 4, held.0 as u32);
                        view.set(memory, 5, held.1 as u32);
                    }
                }
            }
            0
        }
        WM_WINDOWPOSCHANGED => {
            // (The WINDOWPOS whole, #2082.)
            let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            if at != 0 {
                let flags = crate::win32::x64::View::new_at(memory, &crate::win32::x64::WINDOWPOS, at).get32(memory, 6);
                let (cw, ch, x, y, width_moves) = {
                    let shared = ctx.shared.borrow();
                    match shared.gui.window(hwnd) {
                        Some(w) => {
                            let (cw, ch) = client_extent(w);
                            let (l, t, _, _) = nc_insets(w);
                            // (A mirrored parent's child: in device
                            // units, and moved by a change of its width
                            // too, as on Windows: #822.)
                            (cw, ch, rtl::device_left(&shared.gui, w) + l, w.y + t, rtl::in_mirrored_parent(&shared.gui, w))
                        }
                        None => return 0,
                    }
                };
                // (A child's frame changed so that its client area moved, no
                // SWP_NOCLIENTMOVE, says it too: heidi2804.c, #2804.)
                let framed = flags & 0x1020 == 0x20 && ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & WS_CHILD != 0);
                if flags & 0x2 == 0 || framed || (width_moves && flags & 0x1 == 0) {
                    send(ctx, memory, hwnd, WM_MOVE, 0, make_long(x, y));
                }
                if flags & 0x1 == 0 || flags & 0x20 != 0 {
                    let (maximized, minimized) = ctx
                        .shared
                        .borrow()
                        .gui
                        .window(hwnd)
                        .map(|w| (w.maximized, w.minimized))
                        .unwrap_or((false, false));
                    let kind = if minimized {
                        1
                    } else if maximized {
                        2
                    } else {
                        0
                    };
                    // A minimized window has no client area (SIZE_MINIMIZED, 0 x 0).
                    let size = if minimized { 0 } else { make_long(cw, ch) };
                    // (No WM_SIZE for a frame changed around a client area
                    // as large as it was and in the state it was told
                    // last, SWP_NOSIZE | SWP_NOCLIENTSIZE: SetWindowTheme's
                    // on Windows, theme1080b, #1080. A minimize or restore
                    // that changes no size still says its new state.)
                    let unchanged = flags & 0x801 == 0x801
                        && ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.size_told == Some((kind, size)));
                    if !unchanged {
                        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                            w.size_told = Some((kind, size));
                        }
                        send(ctx, memory, hwnd, WM_SIZE, kind, size);
                    }
                }
            }
            0
        }
        WM_GETMINMAXINFO => 0,
        // A WH_CBT hook may refuse it (HCBT_SYSCOMMAND, #793).
        WM_SYSCOMMAND if cbt_refuses(ctx, memory, HCBT_SYSCOMMAND, wparam, lparam) => 0,
        WM_SYSCOMMAND => {
            match wparam & 0xFFF0 {
                0xF060 => {
                    // SC_CLOSE
                    send(ctx, memory, hwnd, WM_CLOSE, 0, 0);
                }
                0xF020 => {
                    show_window(ctx, memory, hwnd, 6);
                }
                0xF030 => {
                    show_window(ctx, memory, hwnd, 3);
                }
                0xF120 => {
                    show_window(ctx, memory, hwnd, 9);
                }
                0xF100 if lparam == 0x20 => {
                    // SC_KEYMENU with a space (Alt+Space): the window menu
                    // opened in the bar's ring, its first item selected
                    // (with a bar or without, #1640, ncmouse1600.c round
                    // r1639, run 51320944469).
                    crate::win32::dlls::registry::menu().key_menu_from(ctx, &mut *memory, hwnd, crate::win32::dlls::registry::KeyStart::System);
                }
                0xF100 => {
                    // SC_KEYMENU: Alt+letter or F10 opens the menu bar.
                    crate::win32::dlls::registry::menu().key_menu(ctx, &mut *memory, hwnd, lparam);
                }
                // SC_MOUSEMENU (the part pressed in the low bits, #1600):
                // with the button held the bar's loop or the system menu
                // as lParam's point says, else the loop entered and left
                // at once (#1617).
                0xF090 => crate::win32::dlls::registry::menu().mouse_menu(ctx, &mut *memory, hwnd, lparam),
                // SC_MOVE and SC_SIZE: from the keyboard; with the frame
                // part pressed in the low bits (HTCAPTION, WMSZ_LEFT to
                // WMSZ_BOTTOMRIGHT), the press's loop at lParam's point,
                // as WM_NCLBUTTONDOWN starts it (#994); lParam 0 (a
                // program's SendMessage(WM_SYSCOMMAND, SC_MOVE | HTCAPTION,
                // 0) from WM_LBUTTONDOWN) at the pointer, the window moved
                // only as far as it goes on (#1600).
                0xF010 | 0xF000 if wparam & 0xF != 0 => {
                    let (x, y) = if lparam == 0 { ctx.shared.borrow().gui.cursor } else { (lo(lparam), hi(lparam)) };
                    let hit = if wparam & 0xFFF0 == 0xF010 { HTCAPTION } else { HTLEFT + (wparam & 0xF) as i32 - 1 };
                    move_size_loop(ctx, memory, hwnd, hit, x, y)
                }
                0xF010 => keyboard_move_size(ctx, memory, hwnd, false),
                0xF000 => keyboard_move_size(ctx, memory, hwnd, true),
                _ => {}
            }
            0
        }
        WM_NCLBUTTONDOWN => {
            match wparam as i32 {
                // The bar and the caption's icon: WM_SYSCOMMAND
                // SC_MOUSEMENU with the part in the low bits, whose
                // DefWindowProc opens the menu (#1600: a window that eats
                // it gets none).
                HTMENU => {
                    send(ctx, memory, hwnd, WM_SYSCOMMAND, 0xF090 | HTMENU as u32, lparam);
                }
                HTCLOSE => {
                    if track_caption_button(ctx, memory, hwnd, HTCLOSE) {
                        send(ctx, memory, hwnd, WM_SYSCOMMAND, 0xF060, lparam);
                    }
                }
                HTMAXBUTTON => {
                    if track_caption_button(ctx, memory, hwnd, HTMAXBUTTON) {
                        let maximized = ctx
                            .shared
                            .borrow()
                            .gui
                            .window(hwnd)
                            .map(|w| w.maximized)
                            .unwrap_or(false);
                        send(
                            ctx,
                            memory,
                            hwnd,
                            WM_SYSCOMMAND,
                            if maximized { 0xF120 } else { 0xF030 },
                            lparam,
                        );
                    }
                }
                HTMINBUTTON => {
                    if track_caption_button(ctx, memory, hwnd, HTMINBUTTON) {
                        send(ctx, memory, hwnd, WM_SYSCOMMAND, 0xF020, lparam);
                    }
                }
                HTSYSMENU => {
                    send(ctx, memory, hwnd, WM_SYSCOMMAND, 0xF090 | HTSYSMENU as u32, lparam);
                }
                // The caption or the frame: WM_SYSCOMMAND SC_MOVE |
                // HTCAPTION or SC_SIZE | the WMSZ edge, whose
                // DefWindowProc runs the loop (#994: Windows' order, and a
                // window that eats SC_MOVE stays where it is).
                HTCAPTION => {
                    send(ctx, memory, hwnd, WM_SYSCOMMAND, 0xF010 | HTCAPTION as u32, lparam);
                }
                HTLEFT..=HTBOTTOMRIGHT => {
                    send(ctx, memory, hwnd, WM_SYSCOMMAND, 0xF000 | sizing_edge(wparam as i32), lparam);
                }
                HTHSCROLL | HTVSCROLL => scroll_track(
                    ctx,
                    memory,
                    hwnd,
                    wparam as i32 == HTVSCROLL,
                    lo(lparam),
                    hi(lparam),
                ),
                _ => {}
            }
            0
        }
        WM_NCLBUTTONDBLCLK => {
            // (The part in the low bits: SC_CLOSE | HTSYSMENU,
            // SC_MAXIMIZE | HTCAPTION, #1600.)
            if wparam as i32 == HTSYSMENU {
                send(ctx, memory, hwnd, WM_SYSCOMMAND, 0xF060 | HTSYSMENU as u32, lparam);
            }
            if wparam as i32 == HTCAPTION {
                let (style, maximized) = ctx
                    .shared
                    .borrow()
                    .gui
                    .window(hwnd)
                    .map(|w| (w.style, w.maximized))
                    .unwrap_or((0, false));
                if style & WS_MAXIMIZEBOX != 0 {
                    send(
                        ctx,
                        memory,
                        hwnd,
                        WM_SYSCOMMAND,
                        (if maximized { 0xF120 } else { 0xF030 }) | HTCAPTION as u32,
                        lparam,
                    );
                }
            }
            0
        }
        WM_SYSKEYDOWN => {
            // Alt or F10 alone arms the menu bar; any other key disarms it.
            ctx.shared.borrow_mut().gui.alt_alone = (wparam == 0x12 || wparam == 0x79)
                && lparam & 0x4000_0000 == 0
                || (wparam == 0x12 && ctx.shared.borrow().gui.alt_alone);
            if wparam == 0x73 && lparam & (1 << 29) != 0 {
                // Alt+F4: SC_CLOSE posted to the top-level window, as
                // Windows does, whichever of its windows has the focus.
                // (Sent to a focused child, DefWindowProc's WM_CLOSE would
                // destroy that child under the program: Notepad++ went on
                // using its destroyed editor and faulted, #55.)
                let top = {
                    let shared = ctx.shared.borrow();
                    let top = shared.gui.top_level_for(hwnd).unwrap_or(hwnd);
                    let no_close = shared.gui.window(top).and_then(|w| class_of_window(&shared.gui, w)).is_some_and(|c| c.style & CS_NOCLOSE != 0);
                    (!no_close).then_some(top)
                };
                if let Some(top) = top {
                    post(ctx, top, WM_SYSCOMMAND, SC_CLOSE, 0);
                }
            }
            0
        }
        WM_SYSKEYUP => {
            let armed = std::mem::take(&mut ctx.shared.borrow_mut().gui.alt_alone);
            if armed && (wparam == 0x12 || wparam == 0x79) {
                let top = ctx.shared.borrow().gui.top_level_for(hwnd).unwrap_or(hwnd);
                send(ctx, memory, top, WM_SYSCOMMAND, 0xF100, 0);
            }
            0
        }
        // Alt+- in a window inside an MDI child: that child's system
        // menu (#1556, mdi1057 round c: an edit's).
        WM_SYSCHAR if wparam == 0x2D && super::mdi_keys::enclosing_child(ctx, hwnd).is_some_and(|child| child != hwnd) => {
            if let Some(child) = super::mdi_keys::enclosing_child(ctx, hwnd) {
                super::mdi_keys::key_minus(ctx, memory, child);
            }
            0
        }
        WM_SYSCHAR => {
            let top = ctx.shared.borrow().gui.top_level_for(hwnd).unwrap_or(hwnd);
            if wparam != 0x0D {
                send(ctx, memory, top, WM_SYSCOMMAND, 0xF100, wparam);
            }
            0
        }
        // (A checkerboard brush of COLOR_3DFACE and COLOR_3DHILIGHT, #2245.)
        WM_CTLCOLORSCROLLBAR => bar_colours::ctl_color_scroll_bar(ctx, wparam),
        WM_CTLCOLORMSGBOX..=WM_CTLCOLORSTATIC => {
            let hdc = wparam;
            let (text, back, brush) = match msg {
                WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => (8, 5, SYSBRUSH_BASE + 5 * 4),
                _ => (18, 15, SYSBRUSH_BASE + 15 * 4),
            };
            let mut shared = ctx.shared.borrow_mut();
            if let Some(dc) = shared.gdi.dcs.get_mut(&hdc) {
                dc.attrs.text_color = gfx::rgb_to_colorref(sys_color(text));
                dc.attrs.bk_color = gfx::rgb_to_colorref(sys_color(back));
            }
            brush
        }
        WM_NCRBUTTONUP => {
            send(ctx, memory, hwnd, WM_CONTEXTMENU, hwnd, lparam);
            0
        }
        WM_CONTEXTMENU if is_caption_point(ctx, hwnd, lo(lparam), hi(lparam)) => {
            crate::win32::dlls::registry::menu().track_system_menu(
                ctx,
                &mut *memory,
                hwnd,
                Some((lo(lparam), hi(lparam))),
            );
            0
        }
        WM_CONTEXTMENU | WM_PARENTNOTIFY => {
            if msg == WM_CONTEXTMENU {
                let parent = ctx
                    .shared
                    .borrow()
                    .gui
                    .window(hwnd)
                    .filter(|w| w.style & WS_CHILD != 0)
                    .map(|w| w.parent)
                    .unwrap_or(0);
                if parent != 0 {
                    send(ctx, memory, parent, msg, wparam, lparam);
                }
            }
            0
        }
        // The wheel, unused by a child: its parent's.
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let parent = {
                let shared = ctx.shared.borrow();
                shared.gui.window(hwnd).filter(|w| w.style & WS_CHILD != 0).map(|w| w.parent).unwrap_or(0)
            };
            if parent != 0 {
                send(ctx, memory, parent, msg, wparam, lparam)
            } else {
                0
            }
        }
        WM_RBUTTONUP => {
            let (sx, sy) = {
                let shared = ctx.shared.borrow();
                rtl::client_to_screen(&shared.gui, hwnd, lo(lparam), hi(lparam))
            };
            send(ctx, memory, hwnd, WM_CONTEXTMENU, hwnd, make_long(sx, sy));
            0
        }
        WM_QUERYENDSESSION | WM_QUERYOPEN => 1,
        _ => 0,
    }
}
