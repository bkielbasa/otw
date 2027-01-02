//! Showing windows, the foreground and activation.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::owned_order;

/// The SetWindowPos flags of a minimize or a restore in place:
/// SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_FRAMECHANGED |
/// SWP_STATECHANGED.
const MIN_MAX_SWP: u32 = 0x0001 | 0x0002 | 0x0004 | 0x0020 | SWP_STATECHANGED;

/// `ShowWindow`. Returns whether the window was previously visible.
/// A window shown or hidden gets WM_WINDOWPOSCHANGING (zeros and
/// `show_flags`) and, once it is, WM_WINDOWPOSCHANGED with its
/// rectangle, as on Windows (#844); so does a window made WS_VISIBLE.
pub fn show_window(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, cmd: u32) -> bool {
    show_window_as(ctx, memory, hwnd, cmd, true)
}

/// ShowWindow for SetWindowPos's SWP_SHOWWINDOW and SWP_HIDEWINDOW,
/// whose own WM_WINDOWPOSCHANGING and WM_WINDOWPOSCHANGED say it.
pub(super) fn show_window_quietly(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, cmd: u32) -> bool {
    show_window_as(ctx, memory, hwnd, cmd, false)
}

/// SWP_STATECHANGED: a placement that maximizes, minimizes or restores
/// the window (WM_WINDOWPOSCHANGING says it, #996). A top-level window's
/// WM_WINDOWPOSCHANGING and WM_WINDOWPOSCHANGED both say it, and GDK
/// learns from it alone that its window is maximized (#2891: Windows
/// Server 2025 and 2022, `zoom2891.c`, run 52649805126).
pub(super) const SWP_STATECHANGED: u32 = 0x8000;

/// Where SW_RESTORE puts a maximized window back: where it was as it was
/// maximized (its parent's client coordinates for a child).
pub(super) fn restore_rect(window: &GuestWindow) -> Option<Rect> {
    let prop = |name: &str| window.props.iter().find(|(n, _)| n == name).map(|(_, v)| *v);
    let (pos, size) = (prop("OTW_RESTORE")?, prop("OTW_RESTORE_SIZE")?);
    Some(Rect::sized(hi(pos), lo(pos), hi(size), lo(size)))
}

/// What SW_SHOWDEFAULT (10) does to a top-level window: the show command
/// the process was started with (STARTUPINFO's wShowWindow with
/// STARTF_USESHOWWINDOW: ShellExecute's nShow or its shortcut's, #1829),
/// which a program's WinMain gets as nCmdShow too; without one,
/// SW_SHOWDEFAULT as before. Any other command is itself.
pub fn show_default(startup_show: Option<u16>, child: bool, cmd: u32) -> u32 {
    match startup_show {
        Some(show) if cmd == 10 && !child && show != 10 => u32::from(show),
        _ => cmd,
    }
}

pub(super) fn show_window_as(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, cmd: u32, tell: bool) -> bool {
    let cmd = {
        let shared = ctx.shared.borrow();
        let child = shared.gui.window(hwnd).is_some_and(|w| w.style & WS_CHILD != 0);
        show_default(shared.startup_show, child, cmd)
    };
    // (An MDI child minimized is an icon in its MDICLIENT; maximized from
    // there, it comes back from where it was first, #1057.)
    if cmd == 3 {
        mdi::before_maximize(ctx, hwnd);
    }
    let info = {
        let shared = ctx.shared.borrow();
        shared.gui.window(hwnd).map(|w| {
            (
                // (The style's bit: a window WM_SETREDRAW FALSE took it
                // from is shown as a hidden one is, #2303.)
                style_visible(w),
                w.style,
                w.parent,
                Rect::sized(w.x, w.y, w.width, w.height),
                w.maximized,
                w.minimized,
                w.visible && w.redraw_off,
            )
        })
    };
    let Some((was_visible, style, parent, rect, maximized, minimized, redraw_off)) = info else {
        return false;
    };
    let child = style & WS_CHILD != 0;
    let show = cmd != 0;
    // HCBT_MINMAX (#793): minimizing, maximizing or restoring, as Wine's
    // window_min_maximize; a WH_CBT hook may keep the window as it is
    // (shown, if it was to be).
    let min_max = match cmd {
        2 | 6 | 7 | 11 | 3 => Some(cmd),
        1 | 4 | 9 | 10 if minimized || maximized => Some(cmd),
        _ => None,
    };
    if min_max.is_some_and(|how| cbt_refuses(ctx, memory, HCBT_MINMAX, hwnd, how)) {
        if !was_visible {
            show_window(ctx, memory, hwnd, 5);
        }
        return was_visible;
    }
    if let Some(shown) = mdi::show(ctx, memory, hwnd, cmd) {
        return shown;
    }
    match cmd {
        // SW_SHOWMAXIMIZED: fill the work area; a child its parent's
        // client area (#996: Windows Server 2022 and 2025, user940.c
        // `994`, run 50504955567: WM_GETMINMAXINFO given that area grown
        // by the child's frame, placed there with SWP_FRAMECHANGED |
        // SWP_STATECHANGED, WS_MAXIMIZE, show state 3; it stays so when
        // the parent is resized, and SW_RESTORE puts it back).
        3 if !maximized => {
            let (sw, sh) = ctx.shared.borrow().gui.screen;
            // (#954, run 50496517569: WM_GETMINMAXINFO, every window
            // asked; it is placed at the ptMaxPosition and ptMaxSize it
            // left, held at WM_WINDOWPOSCHANGING as any placement; a
            // window that is not WS_POPUP and then is as large as the
            // screen from its corner or above fills the work area, its
            // frame outside it.)
            let frame = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.metrics.frame_width(style, 0));
            let info = min_max_info(ctx, memory, hwnd).unwrap_or(MinMaxInfo {
                max_size: (sw + 2 * frame, sh + 2 * frame),
                max_position: (-frame, -frame),
                min_track: (0, 0),
                max_track: (0, 0),
            });
            // (Only now, before WM_WINDOWPOSCHANGING, is it maximized:
            // Audacity's window answers the message above with its own
            // place if it is already, #3020, `place3020.c`.)
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                window.maximized = true;
                window.minimized = false;
                placement::set_restore_rect(window, rect);
            }
            if placement::fits_work_area(style) {
                ctx.shared.borrow_mut().gui.fit_maximized = hwnd;
            }
            set_window_pos(
                ctx,
                memory,
                hwnd,
                0,
                info.max_position.0,
                info.max_position.1,
                info.max_size.0,
                info.max_size.1,
                SWP_STATECHANGED | 0x0020 | if child { 0 } else { 0x0004 },
            );
            ctx.shared.borrow_mut().gui.fit_maximized = 0;
            mdi::maximized(ctx, memory, hwnd);
        }
        // (SW_FORCEMINIMIZE of a window of the caller's: SW_MINIMIZE,
        // #1855, `minmax1855.c` `*-forceminimize`.)
        2 | 6 | 7 | 11 if !child => {
            // (A hidden window is shown minimized: a program started with
            // SW_SHOWMINNOACTIVE asking for SW_SHOWDEFAULT, #1829.)
            if !was_visible && tell {
                send(ctx, memory, hwnd, WM_SHOWWINDOW, 1, 0);
            }
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                window.minimized = true;
                window.visible = true;
                window.redraw_off = false;
            }
            ctx.shared.borrow_mut().gui.mark_dirty();
            // Gone from under the pointer (#699).
            window_left_pointer(&mut ctx.shared.borrow_mut().gui, hwnd);
            // As Windows does (#683): the frame changes, and
            // WM_WINDOWPOSCHANGED (SWP_FRAMECHANGED, so the window reads its
            // new show state from GetWindowPlacement) brings WM_SIZE
            // SIZE_MINIMIZED through DefWindowProc. SW_MINIMIZE does not
            // activate it.
            if !minimized {
                set_window_pos(ctx, memory, hwnd, 0, 0, 0, 0, 0, MIN_MAX_SWP | 0x0010);
            }
            // A minimized window gives up the activation: the next window
            // in Z order that can take it, its owner first
            // (`foreground::next_on_minimize`, #1832), or none does.
            let was_active = ctx.shared.borrow().gui.active_hwnd == hwnd;
            if cmd != 7 && was_active {
                // Nor is it the foreground window any more: a dialog of the
                // shell's that comes and goes, or another program that ends,
                // does not bring it back (#698).
                let pid = ctx.shared.borrow().pid;
                let had_foreground = crate::win32::foreground::window_minimized(pid, hwnd);
                let next = {
                    let shared = ctx.shared.borrow();
                    let owner = shared.gui.window(hwnd).map_or(0, |w| w.owner);
                    crate::win32::foreground::next_on_minimize(&shared.gui, pid, hwnd, owner, had_foreground)
                };
                match next {
                    Some(crate::win32::foreground::Next::Own(next)) => activate(ctx, memory, next, 1),
                    Some(crate::win32::foreground::Next::Other { pid, hwnd: window }) => {
                        deactivate_program(ctx, memory);
                        crate::win32::kobj::with(|k| crate::win32::xmsg::queue_activate(k, pid, window, crate::win32::foreground::HAND_ON_TOP));
                    }
                    None => deactivate_program(ctx, memory),
                }
            }
            return was_visible;
        }
        // (A child maximized too, #996. SW_SHOWNOACTIVATE restores a
        // minimized window as SW_RESTORE does, unactivated, #1855.)
        1 | 9 if (!child && minimized) || maximized => {
            if !restore_window(ctx, memory, hwnd, child, cmd != 1) {
                return was_visible;
            }
        }
        4 if !child && minimized => {
            if !restore_window(ctx, memory, hwnd, child, true) {
                return was_visible;
            }
        }
        _ => {}
    }
    // SW_SHOWNA of a window on show tells it all the same: WM_SHOWWINDOW 1
    // and WM_WINDOWPOSCHANGING (a child's 0x0057, else 0x0053), and no
    // WM_WINDOWPOSCHANGED, where SW_SHOW and SW_SHOWNORMAL send nothing
    // (#2303: Windows Server 2025 and 2022, vis2303.c `show`, run
    // 51860926788).
    if cmd == 8 && tell && was_visible && !minimized && is_window_visible(&ctx.shared.borrow().gui, hwnd) {
        send(ctx, memory, hwnd, WM_SHOWWINDOW, 1, 0);
        if is_window(ctx, hwnd) {
            let wp = scratch(ctx, 48);
            let view = crate::win32::x64::View::new(memory, &crate::win32::x64::WINDOWPOS, wp);
            for (index, value) in [hwnd, 0, 0, 0, 0, 0, if child { 0x57 } else { 0x53 }].iter().enumerate() {
                view.set(memory, index, *value);
            }
            send(ctx, memory, hwnd, WM_WINDOWPOSCHANGING, 0, wp);
            free_scratch(ctx, wp);
        }
        return was_visible;
    }
    // Shown and activated (not by SW_SHOWNA and its like).
    let already_active = !child && ctx.shared.borrow().gui.active_hwnd == hwnd;
    // (Nor by SW_SHOW of a window on show already, which does nothing: a
    // popup given WS_VISIBLE by WM_SETREDRAW or SetWindowLong and not
    // active stays so. #2330, vis2303.c `setredraw hidden` and
    // `setwindowlong`. A minimized one was not measured.)
    let nothing_to_show = cmd == 5 && was_visible && !minimized;
    let activating = show && !child && !matches!(cmd, 4 | 7 | 8) && !(already_active && !was_visible) && !nothing_to_show;
    let mut activated = false;
    if !show && redraw_off {
        redraw::hide_child_with_redraw_off(ctx, hwnd);
    }
    if show != was_visible {
        // (ShowWindow's alone: SetWindowPos's SWP_SHOWWINDOW and
        // SWP_HIDEWINDOW send no WM_SHOWWINDOW. #860: run 50366315121.)
        if tell {
            send(ctx, memory, hwnd, WM_SHOWWINDOW, show as u32, 0);
        }
        // (A child inside a hidden window gets WM_SHOWWINDOW alone, shown
        // or hidden, made WS_VISIBLE or by ShowWindow: #882, run
        // 50393678413.)
        let tell = tell && !(child && !is_visible_chain(&ctx.shared.borrow().gui, parent));
        let wp = if tell { scratch(ctx, 48) } else { 0 };
        // (A hidden window that is the active one already, as a dialog
        // made hidden is, is shown as a child is: 0x0057 and 0x1857; but
        // 0x0043 and 0x1847 when WM_SETREDRAW FALSE hid it. #2330.)
        let shown_again = show && already_active && redraw_off;
        let quiet = child || (show && already_active && !redraw_off) || (show && cmd == 4);
        let flags = show_flags(quiet, show, if show { activating || shown_again } else { already_active });
        if tell {
            let view = crate::win32::x64::View::new(memory, &crate::win32::x64::WINDOWPOS, wp);
            for (index, value) in [hwnd, 0, 0, 0, 0, 0, flags].iter().enumerate() {
                view.set(memory, index, *value);
            }
            send(ctx, memory, hwnd, WM_WINDOWPOSCHANGING, 0, wp);
        }
        {
            let mut shared = ctx.shared.borrow_mut();
            if let Some(window) = shared.gui.window_mut(hwnd) {
                window.visible = show;
                window.redraw_off = false;
            }
            if show {
                invalidate_all(&mut shared.gui, hwnd);
            } else if child {
                invalidate_parent_area(&mut shared.gui, parent, rect);
            }
            shared.gui.mark_dirty();
        }
        if !show && child && tell {
            redraw::erase_parent_now(ctx, memory, parent);
        }
        if tell {
            // A top-level window is activated before its
            // WM_WINDOWPOSCHANGED: the window that was active is told,
            // then this one gets a second WM_WINDOWPOSCHANGING (0x0003)
            // and its WM_NCACTIVATE, WM_ACTIVATE and the focus. Its
            // WM_WINDOWPOSCHANGED says SWP_NOZORDER (0x1847) unless that
            // brought it above another window (0x1843: shown again
            // after the window activated in its place). #860: run
            // 50366315121.
            let mut raised = false;
            if activating && is_window(ctx, hwnd) {
                raised = {
                    let shared = ctx.shared.borrow();
                    let top = shared.gui.top_level_for(hwnd).unwrap_or(hwnd);
                    window_behind_another(&shared.gui, top)
                };
                activate_told(ctx, memory, hwnd, 1, PosTold::Changing);
                activated = true;
            } else if show && already_active && is_window(ctx, hwnd) {
                // (Activated while hidden, a window took neither the
                // foreground nor its place above the others: it does
                // now, with no message. IrfanView's Print Preview, which
                // sets the focus in its WM_INITDIALOG.)
                activate_told(ctx, memory, hwnd, 1, PosTold::Nothing);
            } else if show && !child && cmd == 8 {
                // (SW_SHOWNA puts it above the other windows without
                // activating it: 0x1853 when that moved it, and 0x1847
                // when it is activated later. #2330, vis2303.c `show`.)
                raised = raise(&mut ctx.shared.borrow_mut().gui, hwnd);
            }
            let device = {
                let shared = ctx.shared.borrow();
                shared.gui.window(hwnd).map(|w| (rtl::device_left(&shared.gui, w), w.y, w.width, w.height))
            };
            if let Some((x, y, w, h)) = device {
                let view = crate::win32::x64::View::new(memory, &crate::win32::x64::WINDOWPOS, wp);
                let changed = changed_flags(if raised { flags } else { flags | 0x4 }, false, false)
                    | shown_bits(child, show)
                    | if shown_again && !child { SHOWN_AGAIN } else { 0 };
                for (index, value) in [hwnd, 0, x as u32, y as u32, w as u32, h as u32, changed].iter().enumerate() {
                    view.set(memory, index, *value);
                }
                send(ctx, memory, hwnd, WM_WINDOWPOSCHANGED, 0, wp);
            }
            free_scratch(ctx, wp);
        }
        // The first time ShowWindow shows an overlapped window it gets
        // its size and position (after WM_WINDOWPOSCHANGED): its first,
        // unless it was moved or sized since it was made. A child and a
        // WS_POPUP window got theirs as they were made, and SetWindowPos's
        // SWP_SHOWWINDOW sends none. (#860: run 50366315121.)
        let first_show = show && tell && !sized_when_made(style) && {
            let mut shared = ctx.shared.borrow_mut();
            match shared.gui.window_mut(hwnd) {
                Some(window) if !window.props.iter().any(|(k, _)| k == "otw_shown") => {
                    window.props.push(("otw_shown".into(), 1));
                    true
                }
                _ => false,
            }
        };
        if first_show {
            let geometry = {
                let shared = ctx.shared.borrow();
                shared.gui.window(hwnd).map(|w| {
                    let (cw, ch) = client_size(w);
                    let (l, t, _, _) = nc_insets(w);
                    (cw, ch, rtl::device_left(&shared.gui, w) + l, w.y + t, w.maximized)
                })
            };
            if let Some((cw, ch, x, y, maximized)) = geometry {
                send(
                    ctx,
                    memory,
                    hwnd,
                    WM_SIZE,
                    if maximized { 2 } else { 0 },
                    make_long(cw, ch),
                );
                send(ctx, memory, hwnd, WM_MOVE, 0, make_long(x, y));
            }
        }
        if !show {
            // (Hidden by SetWindowPos or DeferWindowPos, with any flags,
            // the active window stays the active one, the foreground one
            // and the one with the focus, and is sent no message of an
            // activation; shown again, neither. ShowWindow's SW_HIDE hands
            // all three on. #2392: Windows Server 2025 and 2022,
            // msg2392.c `hide`, run 52407766471.)
            let keeps_activation = !tell && !child;
            let had_foreground = !child && !keeps_activation && {
                let pid = ctx.shared.borrow().pid;
                crate::win32::foreground::window_gone(pid, hwnd)
            };
            window_left_pointer(&mut ctx.shared.borrow_mut().gui, hwnd);
            let (focus_inside, active) = {
                let shared = ctx.shared.borrow();
                (
                    shared.gui.focus_hwnd == hwnd
                        || is_descendant(&shared.gui, shared.gui.focus_hwnd, hwnd),
                    shared.gui.active_hwnd == hwnd,
                )
            };
            if focus_inside && child {
                set_focus(ctx, memory, parent);
            }
            if active && !child && !keeps_activation {
                let owner = ctx.shared.borrow().gui.window(hwnd).map(|w| w.owner).unwrap_or(0);
                // (The hidden window is told it is no longer active, and
                // the next gets WM_WINDOWPOSCHANGING and
                // WM_WINDOWPOSCHANGED before its WM_NCACTIVATE: #860.)
                activate_next(ctx, memory, hwnd, owner, had_foreground, PosTold::Both);
            }
        }
    }
    if activating && !activated {
        // (Shown by SetWindowPos: its second WM_WINDOWPOSCHANGING too.
        // A window already on show is activated as before.)
        activate_told(ctx, memory, hwnd, 1, if was_visible { PosTold::Nothing } else { PosTold::Changing });
    }
    was_visible
}

/// A minimized or maximized window restored (SW_RESTORE, SW_SHOWNORMAL,
/// SW_SHOWNOACTIVATE of a minimized one): false when the program refused
/// (WM_QUERYOPEN), nothing changed. Restored from the taskbar or its
/// button, a window minimized from maximized is maximized again
/// (WPF_RESTORETOMAXIMIZED) when `to_max` (SW_RESTORE, SW_SHOWNOACTIVATE,
/// SC_RESTORE); SW_SHOWNORMAL and OpenIcon put it at its normal size
/// (#1855: Windows Server 2025 and 2022, `minmax1855.c`, run 51544999553,
/// the `max-*-restore`, `-shownoactivate`, `-screstore`, `-shownormal`
/// and `-openicon` lines).
fn restore_window(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, child: bool, to_max: bool) -> bool {
    let minimized = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.minimized);
    if minimized && send(ctx, memory, hwnd, WM_QUERYOPEN, 0, 0) == 0 {
        return false;
    }
    let restore = {
        let mut shared = ctx.shared.borrow_mut();
        let window = shared.gui.window_mut(hwnd);
        window.map(|w| {
            let to_max = to_max && w.minimized && w.maximized;
            w.minimized = false;
            let was_max = w.maximized && !to_max;
            w.maximized = to_max;
            let prop = |name: &str| w.props.iter().find(|(n, _)| n == name).map(|(_, v)| *v);
            (was_max, prop("OTW_RESTORE"), prop("OTW_RESTORE_SIZE"))
        })
    };
    if let Some((true, Some(pos), Some(size))) = restore {
        set_window_pos(
            ctx,
            memory,
            hwnd,
            0,
            hi(pos),
            lo(pos),
            hi(size),
            lo(size),
            SWP_STATECHANGED | 0x0020 | if child { 0 } else { 0x0004 },
        );
        mdi::restored(ctx, memory, hwnd);
    } else {
        // Back from the taskbar in place: WM_WINDOWPOSCHANGED with
        // SWP_FRAMECHANGED (Firefox learns from it that it is no
        // longer minimized and presents again, #683), WM_SIZE
        // SIZE_RESTORED (or SIZE_MAXIMIZED) through DefWindowProc,
        // and the whole window repainted.
        set_window_pos(ctx, memory, hwnd, 0, 0, 0, 0, 0, MIN_MAX_SWP);
        invalidate_all(&mut ctx.shared.borrow_mut().gui, hwnd);
    }
    true
}

/// Whether a top-level window is one the user can see: on show and with
/// an area (a WS_VISIBLE window of size 0 x 0, such as WiX Burn's message
/// window, is not; a minimized one is, on the taskbar).
pub fn shown_to_the_user(window: &GuestWindow) -> bool {
    window.visible && window.width > 0 && window.height > 0
}

/// `SetForegroundWindow(hwnd)`: whether the window is the foreground one
/// now. As far as Windows' rules let the calling process (`foreground`),
/// its own window is activated, another process's is activated by that
/// process's thread; when they do not, nothing is activated and the
/// window's taskbar button flashes instead (#138).
pub fn set_foreground_window(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> bool {
    let me = ctx.shared.borrow().pid;
    if let Some(owner) = crate::win32::xmsg::other_process(ctx, hwnd) {
        if !crate::win32::kobj::with(|k| k.running(owner)) {
            ctx.shared.borrow_mut().last_error = crate::win32::xmsg::ERROR_INVALID_WINDOW_HANDLE;
            return false;
        }
        let taken = crate::win32::kobj::with(|k| k.give_foreground(me, owner, hwnd));
        crate::win32::xmsg::activate_in(ctx, memory, owner, hwnd, taken);
        return taken;
    }
    let top = ctx.shared.borrow().gui.top_level_for(hwnd);
    let Some(top) = top else {
        ctx.shared.borrow_mut().last_error = crate::win32::xmsg::ERROR_INVALID_WINDOW_HANDLE;
        return false;
    };
    if !crate::win32::kobj::with(|k| k.may_take_foreground(me)) {
        if std::env::var_os("OTW_TRACE_INPUT").is_some() {
            let fg = crate::win32::foreground::current();
            eprintln!("[input] SetForegroundWindow {top:#x} of process {me:#x} refused: the foreground is {:#x} of process {:#x}", fg.hwnd, fg.pid);
        }
        flash_window(ctx, top, true);
        return false;
    }
    activate(ctx, memory, top, 1);
    true
}

/// Start (`on`) or stop a top-level window's taskbar button flashing;
/// whether the window was active (FlashWindow's result).
pub fn flash_window(ctx: &ApiContext, hwnd: u32, on: bool) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let Some(top) = shared.gui.top_level_for(hwnd) else { return 0 };
    let was_active = shared.gui.active_hwnd == top;
    let flashing = &mut shared.gui.flashing;
    flashing.retain(|&w| w != top);
    // The window in use does not flash.
    if on && !was_active {
        flashing.push(top);
    }
    shared.gui.mark_dirty();
    was_active as u32
}

/// Activate a top-level window: z-order, WM_NCACTIVATE, WM_ACTIVATE, focus.
/// As SetActiveWindow, SetForegroundWindow, SetFocus (of a window in
/// another top-level window) and a click do (#882: Windows Server 2022
/// and 2025, windows-oracle run 50393678413, testdata/
/// frame883-windows.txt): after the window that was active is told, the
/// window gets WM_WINDOWPOSCHANGING with SWP_NOSIZE | SWP_NOMOVE
/// (0x0003), and WM_WINDOWPOSCHANGED (0x1803) if that brought it above
/// another window: not when it is hidden (a dialog made hidden, whose
/// first control takes the focus) or in front already.
pub fn activate(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, how: u32) {
    let told = {
        let shared = ctx.shared.borrow();
        let top = shared.gui.top_level_for(hwnd).unwrap_or(hwnd);
        if shared.gui.window(top).is_some_and(|w| w.visible) && window_behind_another(&shared.gui, top) {
            PosTold::Both
        } else {
            PosTold::Changing
        }
    };
    activate_told(ctx, memory, hwnd, how, told);
}

/// Whether another window on show is in front of the top-level window
/// `top`: not one it owns.
pub(super) fn window_behind_another(gui: &GuiState, top: u32) -> bool {
    let owned = |w: &GuestWindow| w.hwnd == top || w.owner == top;
    gui.windows.iter().skip_while(|w| w.hwnd != top).any(|w| w.style & WS_CHILD == 0 && w.visible && !owned(w))
}

/// Brings the top-level window `top`, its owners and their owned windows
/// ([`owned_order`]) to the top of the z-order, under the topmost windows. Whether that put it above
/// another window on show.
fn raise(gui: &mut GuiState, top: u32) -> bool {
    let above = |gui: &GuiState| -> Vec<u32> {
        let others = gui.windows.iter().skip_while(|w| w.hwnd != top).skip(1);
        others.filter(|w| w.style & WS_CHILD == 0 && w.visible && w.owner != top).map(|w| w.hwnd).collect()
    };
    let before = above(gui);
    let group = owned_order::group(&gui.windows, top, true);
    for mut window in owned_order::take(&mut gui.windows, &group) {
        // (At the top: no longer at the bottom, #1858.)
        crate::win32::zorder::set_lowered(&mut window, false);
        gui.windows.push(window);
    }
    // Topmost windows stay above.
    let topmost: Vec<u32> = gui.windows.iter().filter(|w| w.ex_style & WS_EX_TOPMOST != 0 && w.parent == 0).map(|w| w.hwnd).collect();
    for hwnd in topmost {
        if let Some(index) = gui.windows.iter().position(|w| w.hwnd == hwnd) {
            let window = gui.windows.remove(index);
            gui.windows.push(window);
        }
    }
    gui.mark_dirty();
    let after = above(gui);
    before.iter().any(|hwnd| !after.contains(hwnd))
}

/// Which of the window position messages an activation sends the window
/// before its WM_NCACTIVATE (#860: Windows Server 2022 and 2025, run
/// 50366315121): a window being shown, or placed by SetWindowPos, gets
/// WM_WINDOWPOSCHANGING with SWP_NOSIZE | SWP_NOMOVE (0x0003), its
/// WM_WINDOWPOSCHANGED being the show's; a window activated because the
/// active one was hidden or destroyed gets that and WM_WINDOWPOSCHANGED
/// with its rectangle and 0x1803.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PosTold {
    Nothing,
    Changing,
    Both,
}

/// [`activate`], with the window position messages of `told`.
pub fn activate_told(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, how: u32, told: PosTold) {
    let top = {
        let shared = ctx.shared.borrow();
        shared.gui.top_level_for(hwnd)
    };
    let Some(top) = top else {
        return;
    };
    let previous = ctx.shared.borrow().gui.active_hwnd;
    // A WH_CBT hook may keep it from being activated (HCBT_ACTIVATE, #793):
    // CBTACTIVATESTRUCT (whether by a click, the window active now).
    if previous != top && hooked(ctx, memory, WH_CBT) {
        let cbt = scratch(ctx, 16);
        crate::win32::x64::write_struct(memory, &crate::win32::x64::CBTACTIVATESTRUCT, cbt, &[u32::from(how == 2), previous]);
        let refused = cbt_refuses(ctx, memory, HCBT_ACTIVATE, top, cbt);
        free_scratch(ctx, cbt);
        if refused {
            return;
        }
    }
    // The menu loop of the window active until now ends first (#2286).
    crate::win32::dlls::registry::menu().end_for_activation(ctx, &mut *memory, top);
    // A window on show takes the foreground too, as far as Windows' rules
    // let its process. One nobody can see never does (#135: WiX Burn's
    // "WixBurnMessageWindow" is a WS_VISIBLE popup of size 0 x 0, made by
    // its elevated engine as soon as it starts).
    let (visible, pid) = {
        let shared = ctx.shared.borrow();
        (shared.gui.window(top).is_some_and(shown_to_the_user), shared.pid)
    };
    // One the rules keep from the foreground flashes on the taskbar
    // instead, as a background program's new window does on Windows.
    let before = crate::win32::foreground::current();
    let refused = visible && !crate::win32::foreground::take(pid, top);
    // Taken from another process (or the shell): the keys are the
    // keyboard's for it, before its WM_ACTIVATE (#2077). And when no
    // window of its own had it since its last one went (#3007).
    if visible && !refused {
        let fg = crate::win32::foreground::current();
        if fg.pid == pid {
            let gui = &mut ctx.shared.borrow_mut().gui;
            if !crate::win32::keystate::held::foreground_taken(gui, fg.generation) && before.pid == pid && before.hwnd == 0 {
                crate::win32::keystate::held::foreground_regained(gui);
            }
        }
    }
    let was_refused = {
        let gui = &mut ctx.shared.borrow_mut().gui;
        gui.flashing.retain(|&w| w != top);
        if refused {
            gui.flashing.push(top);
        }
        let was_refused = gui.refused_active == top && gui.active_hwnd == top;
        gui.refused_active = if refused { top } else { 0 };
        was_refused
    };
    raise(&mut ctx.shared.borrow_mut().gui, top);
    // Refused, it lies right under the foreground window, not on top of
    // it (#3081; measured, notes/fgpass3081.md: `[ S M1 X ]`).
    if refused {
        crate::win32::zorder::refused_under_foreground(pid);
    }
    if previous == top {
        // The active window, refused the foreground until now, has it:
        // its frame is told, and nothing else (`w-child-key-click`).
        if was_refused && !refused && visible {
            dwm_drawn::send_nc_activate(ctx, memory, top, true);
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(top) {
                window.nc_dirty = true;
            }
        }
        return;
    }
    if previous != 0 && is_window(ctx, previous) {
        dwm_drawn::send_nc_activate(ctx, memory, previous, false);
        send(ctx, memory, previous, WM_ACTIVATE, 0, top);
    }
    if told != PosTold::Nothing {
        let wp = scratch(ctx, 48);
        let view = crate::win32::x64::View::new(memory, &crate::win32::x64::WINDOWPOS, wp);
        for (index, value) in [top, 0, 0, 0, 0, 0, 0x3].iter().enumerate() {
            view.set(memory, index, *value);
        }
        send(ctx, memory, top, WM_WINDOWPOSCHANGING, 0, wp);
        let rect = ctx.shared.borrow().gui.window(top).map(|w| (w.x, w.y, w.width, w.height));
        if let (PosTold::Both, Some((x, y, w, h))) = (told, rect) {
            for (index, value) in [top, 0, x as u32, y as u32, w as u32, h as u32, changed_flags(0, false, false)].iter().enumerate() {
                view.set(memory, index, *value);
            }
            send(ctx, memory, top, WM_WINDOWPOSCHANGED, 0, wp);
        }
        free_scratch(ctx, wp);
        if !is_window(ctx, top) {
            return;
        }
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.active_hwnd = top;
        // (Once activated, it may be given the activation back when the
        // active window is hidden or destroyed: `other_window`, #1832; and
        // it is its owner's last active popup, #3027.)
        note_activated(&mut shared.gui, top);
    }
    if previous == 0 {
        send(ctx, memory, top, WM_ACTIVATEAPP, 1, 0);
    }
    // (Refused the foreground it is its thread's active window and has
    // the focus, but its frame is told to look inactive: WM_NCACTIVATE 0,
    // then WM_ACTIVATE 1 and WM_SETFOCUS, `w-child-key`.)
    dwm_drawn::send_nc_activate(ctx, memory, top, !refused);
    let minimized = ctx
        .shared
        .borrow()
        .gui
        .window(top)
        .map(|w| w.minimized)
        .unwrap_or(false);
    send(
        ctx,
        memory,
        top,
        WM_ACTIVATE,
        make_long(how as i32, minimized as i32),
        previous,
    );
    // DefWindowProc sets focus on activation; make sure focus is inside.
    let focus = ctx.shared.borrow().gui.focus_hwnd;
    let inside = {
        let shared = ctx.shared.borrow();
        focus == top || is_descendant(&shared.gui, focus, top)
    };
    // A disabled window too: an owner that a modal dialog (or the
    // program, as Qt does with WS_DISABLED) still disables when the
    // dialog goes takes the activation and the focus (#136).
    if !inside && is_window(ctx, top) && ctx.shared.borrow().gui.active_hwnd == top {
        focus_window(ctx, memory, top);
    }
}

/// This program lost the foreground to another one: its active window
/// becomes inactive and loses the focus, as with WM_ACTIVATEAPP(FALSE).
pub fn deactivate_program(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let previous = ctx.shared.borrow().gui.active_hwnd;
    if previous == 0 || !is_window(ctx, previous) {
        return;
    }
    dwm_drawn::send_nc_activate(ctx, memory, previous, false);
    send(ctx, memory, previous, WM_ACTIVATE, 0, 0);
    send(ctx, memory, previous, WM_ACTIVATEAPP, 0, 0);
    let focus = ctx.shared.borrow().gui.focus_hwnd;
    if focus != 0 {
        send(ctx, memory, focus, WM_KILLFOCUS, 0, 0);
    }
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.focus_hwnd = 0;
    shared.gui.active_hwnd = 0;
    // Its frame is drawn again as inactive.
    if let Some(window) = shared.gui.window_mut(previous) {
        window.nc_dirty = true;
    }
    shared.gui.mark_dirty();
}

/// Whether SetWindowPlacement shows a window before it places it: a
/// hidden window shown at its normal size (SW_SHOWNORMAL, SW_SHOW,
/// SW_RESTORE, SW_SHOWDEFAULT) is visible by the time it gets the
/// WM_SIZE of its new size. Programs lay their bars out there by what is
/// visible (Notepad++ counts its rebar only when IsWindowVisible says so,
/// and lays out nothing again after it is shown).
pub(super) fn placement_shows_first(hidden: bool, show: u32) -> bool {
    hidden && matches!(show, 1 | 5 | 9 | 10)
}
