//! Window destruction and the windows of ended threads.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Thread `thread` ended (#856): its windows are destroyed, as measured
/// on Windows (scripts/windows-oracle/threadend.c, testdata/
/// threadend-windows.txt; the same for a thread that returns, calls
/// ExitThread or is ended with TerminateThread). No window of the thread
/// gets a message (no WM_DESTROY, no WM_NCDESTROY, and no WM_PARENTNOTIFY
/// for its child of another thread's window): they are gone at once, the
/// messages posted to them with them. Another thread's child of one of
/// them gets WM_NCDESTROY alone, when its own thread next looks for
/// messages, and is gone then; another thread's popup one of them owned
/// stays, owned by nobody. The hooks the thread set go (and those set for
/// it), its timers, the caret, the capture and the focus if they were
/// its windows'; when its window was the active one, another is
/// activated by that window's own thread when it next looks. Senders
/// waiting for its windows are let go (`cross`), and what it was sending
/// is taken back.
pub fn thread_ended(ctx: &ApiContext, thread: u32) {
    let pid = ctx.shared.borrow().pid;
    let (own, orphans, senders, afar) = {
        let mut shared = ctx.shared.borrow_mut();
        let main = shared.main_thread;
        let gui = &mut shared.gui;
        let of_thread = |w: &GuestWindow| w.thread == thread || (w.thread == 0 && thread == main);
        let own: Vec<u32> = gui.windows.iter().filter(|w| of_thread(w)).map(|w| w.hwnd).collect();
        let mut afar: Vec<u64> = Vec::new();
        // Hooks: its own are gone (UnhookWindowsHookEx: no such hook);
        // one being called goes when it returns (#793).
        let running: Vec<u32> = gui.running_hooks.iter().map(|r| r.handle).collect();
        let mut dead = Vec::new();
        gui.hooks.retain_mut(|h| {
            if h.owner == thread && h.thread != thread {
                if running.contains(&h.handle) {
                    h.proc_va = 0;
                    return true;
                }
                return false;
            }
            if h.thread == thread && h.thread != 0 {
                if h.owner != thread {
                    dead.push(h.handle);
                }
                return false;
            }
            true
        });
        gui.dead_hooks.extend(dead);
        // A menu up for one of its windows (or a window inside one) ends
        // with nothing sent, and another can be tracked at once (#1663,
        // ncmouse1600.c round r1651, run 51331086673: the thread ended by
        // ExitThread in a message its menu loop handed out, or by
        // TerminateThread; its window heard nothing more; the main
        // thread's TrackPopupMenu afterwards opened and ended as ever).
        // Its loop, if it looks again, sends nothing more.
        let menu_owner = gui.menu_loop.filter(|state| !state.closed).map(|state| state.owner);
        if menu_owner.is_some_and(|owner| own.contains(&owner) || own.iter().any(|&h| is_descendant(gui, owner, h))) {
            if let Some(state) = gui.menu_loop.as_mut() {
                state.closed = true;
            }
            gui.open_menus.clear();
            gui.menu_tracking = false;
            gui.menu_end = false;
            if gui.menu_bar_hot.is_some_and(|(hwnd, _)| own.contains(&hwnd)) {
                gui.menu_bar_hot = None;
            }
        }
        gui.timers.retain(|t| t.thread != thread || t.thread == 0);
        gui.thread_posted.retain(|(t, _)| *t != thread);
        // Other processes' messages it was carrying out, or was to
        // (#857): their senders are told that nothing answers.
        afar.extend(gui.receiving.iter().filter(|r| r.thread == thread && r.remote != 0).map(|r| r.remote));
        afar.extend(gui.sent.iter().filter(|s| s.remote != 0 && s.from == 0 && own.contains(&s.hwnd)).map(|s| s.remote));
        gui.sent.retain(|s| !(s.remote != 0 && s.from == 0 && own.contains(&s.hwnd)));
        // (Its own SendMessageCallback ones to other processes.)
        gui.sent.retain(|s| !(s.remote != 0 && s.from == thread));
        gui.receiving.retain(|r| r.thread != thread);
        // What it was sending: one not begun is not delivered, one being
        // carried out goes on (ISMEX_REPLIED).
        let sending: Vec<u64> = gui.sent.iter().filter(|s| s.from == thread && s.remote == 0).map(|s| s.id).collect();
        gui.sent.retain(|s| !(sending.contains(&s.id) && !s.taken));
        gui.sent.retain(|s| !(s.from == thread && s.remote == 0 && s.taken && (s.notify || s.callback.is_some())));
        for receiving in gui.receiving.iter_mut().filter(|r| sending.contains(&r.id)) {
            receiving.flags |= ISMEX_REPLIED;
        }
        // What was sent to its windows without waiting goes; who waits
        // is woken and finds the thread gone (`cross`).
        gui.sent.retain(|s| !(s.to == thread && s.remote == 0 && (s.notify || s.callback.is_some()) && !s.destroys));
        let senders: Vec<u32> = gui.sent.iter().filter(|s| s.to == thread && s.remote == 0).map(|s| s.from).collect();
        if own.is_empty() {
            (own, Vec::new(), senders, afar)
        } else {
            // Other threads' windows inside its windows (deepest first),
            // and other threads' popups its windows own.
            let mut orphans: Vec<(u32, u32)> = Vec::new();
            let mut stack: Vec<u32> = own.clone();
            while let Some(parent) = stack.pop() {
                for kid in gui.windows.iter().filter(|w| w.parent == parent && w.style & WS_CHILD != 0) {
                    if !own.contains(&kid.hwnd) && !orphans.iter().any(|(h, _)| *h == kid.hwnd) {
                        orphans.push((kid.hwnd, if kid.thread == 0 { main } else { kid.thread }));
                        stack.push(kid.hwnd);
                    }
                }
            }
            orphans.reverse();
            for window in gui.windows.iter_mut() {
                if own.contains(&window.owner) && !own.contains(&window.hwnd) {
                    window.owner = 0;
                }
                if orphans.iter().any(|(h, _)| *h == window.hwnd) {
                    window.visible = false;
                }
            }
            (own, orphans, senders, afar)
        }
    };
    for id in afar {
        crate::win32::xmsg::receiver_gone(ctx, id);
    }
    // (What it sent to other processes and waited for.)
    let pending: Vec<crate::win32::xmsg::Pending> = {
        let mut shared = ctx.shared.borrow_mut();
        let (gone, kept) = std::mem::take(&mut shared.gui.remote_sends).into_iter().partition(|p| p.thread == thread);
        shared.gui.remote_sends = kept;
        gone
    };
    for sent in pending {
        crate::win32::xmsg::abandon(sent.target, sent.id);
    }
    for from in senders {
        crate::win32::sync::wake(ctx, sent_wake_key(from), true);
    }
    if own.is_empty() {
        return;
    }
    if std::env::var_os("OTW_TRACE_THREADS").is_some() || std::env::var_os("OTW_TRACE_MSG").is_some() {
        eprintln!("[thread] thread {thread} ended: its windows {own:x?} are destroyed");
    }
    // The window activated in place of one of its windows.
    let next = {
        let shared = ctx.shared.borrow();
        let gui = &shared.gui;
        let active = gui.active_hwnd;
        if active != 0 && (own.contains(&active) || own.iter().any(|&h| is_descendant(gui, active, h))) {
            Some(other_window_but(gui, &own, &orphans))
        } else {
            None
        }
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        let gui = &mut shared.gui;
        let inside = |gui: &GuiState, hwnd: u32| hwnd != 0 && (own.contains(&hwnd) || own.iter().any(|&h| is_descendant(gui, hwnd, h)));
        if inside(gui, gui.capture) {
            gui.capture = 0;
        }
        if inside(gui, gui.focus_hwnd) {
            gui.focus_hwnd = 0;
        }
        if own.contains(&gui.main_hwnd) {
            gui.main_hwnd = 0;
        }
        if let Some(next) = next {
            gui.active_hwnd = 0;
            gui.pending_activate = next;
            gui.pending_restore = false;
        }
        if gui.pending_activate.is_some_and(|h| own.contains(&h)) {
            gui.pending_activate = None;
        }
        // Another thread's child gets its WM_NCDESTROY from its thread.
        for &(hwnd, to) in &orphans {
            gui.next_sent += 1;
            let id = gui.next_sent;
            gui.sent.push(crate::win32::SentMessage { id, from: 0, to, hwnd, message: WM_NCDESTROY, notify: true, destroys: true, ..Default::default() });
        }
    }
    for &hwnd in &own {
        crate::win32::clipboard::owner_window_gone(ctx, hwnd);
        let top = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & WS_CHILD == 0);
        destroy_window_record(ctx, hwnd);
        if top {
            crate::win32::foreground::window_gone(pid, hwnd);
        }
    }
    if !orphans.is_empty() || next.is_some() {
        crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_MESSAGES);
    }
}

/// The topmost window that can be activated and is none of `own` nor of
/// `orphans` (see [`thread_ended`]).
fn other_window_but(gui: &GuiState, own: &[u32], orphans: &[(u32, u32)]) -> Option<u32> {
    const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
    gui.windows
        .iter()
        .rev()
        .find(|w| {
            !own.contains(&w.hwnd)
                && !orphans.iter().any(|(o, _)| *o == w.hwnd)
                && (w.parent == 0 || w.style & WS_CHILD == 0)
                && w.visible
                && !w.minimized
                && !w.disabled
                && w.ex_style & WS_EX_NOACTIVATE == 0
                && w.class != "#32768"
        })
        .map(|w| w.hwnd)
}

/// A destroyed window's messages leave its thread's queue, as Windows
/// takes them out (#445; `scripts/windows-oracle/deadqueue.c`): what was
/// posted to it, the WM_CHAR a TranslateMessage queued for it. No thread's
/// GetMessage or PeekMessage gets them afterwards. Keyboard input already
/// routed to it goes where Windows routes a key at the time it is taken:
/// the focus, else the active window, else nowhere (a key-up whose
/// key-down closed the form is lost).
pub(super) fn forget_messages(gui: &mut GuiState, hwnd: u32) {
    gui.posted.retain(|m| m.hwnd != hwnd);
    gui.pending_chars.retain(|m| m.hwnd != hwnd);
    if !gui.queue.iter().any(|m| m.hwnd == hwnd) {
        return;
    }
    let keys_to = [gui.focus_hwnd, gui.active_hwnd]
        .into_iter()
        .find(|&h| h != 0 && h != hwnd && gui.window(h).is_some() && !is_descendant(gui, h, hwnd));
    let mut buttons = Vec::new();
    gui.queue.retain_mut(|m| {
        if m.hwnd != hwnd {
            return true;
        }
        match keys_to {
            Some(to) if (WM_KEYDOWN..=WM_SYSKEYUP).contains(&m.message) => {
                m.hwnd = to;
                true
            }
            _ => {
                if crate::win32::keystate::button_of(m).is_some() || matches!(m.message, WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP) {
                    buttons.push(*m);
                }
                false
            }
        }
    });
    // (A button's message gone with its window still presses or lets go
    // the button for GetKeyState: no button stays down for the program.
    // A key's too, with no window left to take it: the Alt let go after
    // the Alt+N that closed the program's only window, #3007.)
    for message in buttons {
        crate::win32::keystate::taken(gui, &message);
    }
}

/// Whether a thread's DestroyWindow, or DefWindowProc's WM_CLOSE, is
/// refused for `hwnd`, the last error then ERROR_ACCESS_DENIED: another
/// thread's window (one it made in this thread's window, or owned by it,
/// too), another process's, or the desktop. No hook hears of it and the
/// window none (#2392: msg2392.c `threads`, run 52418486286).
pub(super) fn destroy_refused(ctx: &ApiContext, memory: &dyn GuestMemory, hwnd: u32) -> bool {
    let refused = hwnd == DESKTOP_HWND
        || other_thread_of(ctx, hwnd, memory.current_thread()).is_some()
        || crate::win32::xmsg::other_process(ctx, hwnd).is_some();
    if refused {
        ctx.shared.borrow_mut().last_error = 5; // ERROR_ACCESS_DENIED
    }
    refused
}

pub fn destroy_window(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> bool {
    destroy_window_as(ctx, memory, hwnd, false)
}

/// DestroyWindow, or (`with_owner`) the end of a window whose owner is
/// destroyed, whose WM_WINDOWPOSCHANGED has none of `shown_bits`: 0x1897
/// (#2330: ncmouse1600.c's round r1651, run 51331086673).
fn destroy_window_as(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, with_owner: bool) -> bool {
    let info = {
        let shared = ctx.shared.borrow();
        shared.gui.window(hwnd).map(|w| {
            (
                w.parent,
                w.style,
                Rect::sized(w.x, w.y, w.width, w.height),
                w.visible,
                w.id,
            )
        })
    };
    let Some((parent, style, rect, visible, id)) = info else {
        return false;
    };
    // A menu up for it (or a window inside it) ends first, before its
    // parent's WM_PARENTNOTIFY and its hiding (#1651).
    crate::win32::dlls::registry::menu().end_for_destroy(ctx, &mut *memory, hwnd);
    if !is_window(ctx, hwnd) {
        return true;
    }
    let mdi_client = mdi::client_of_child(ctx, hwnd);
    let child = style & WS_CHILD != 0;
    if child {
        let ex = ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.ex_style)
            .unwrap_or(0);
        if ex & WS_EX_NOPARENTNOTIFY == 0 {
            send(
                ctx,
                memory,
                parent,
                WM_PARENTNOTIFY,
                make_long(WM_DESTROY as i32, id as i32),
                hwnd,
            );
        }
    }
    if visible {
        // A shown child that has the focus (or holds it) hands it to its
        // parent as it is hidden, as ShowWindow(SW_HIDE) does: a key-up
        // after the key-down that destroyed a control goes to the parent
        // (#445). A child of a window being destroyed is not shown by then.
        let focus_to_parent = child && {
            let gui = &ctx.shared.borrow().gui;
            is_visible_chain(gui, hwnd) && (gui.focus_hwnd == hwnd || is_descendant(gui, gui.focus_hwnd, hwnd))
        };
        if focus_to_parent {
            set_focus(ctx, memory, parent);
        }
        // A window on show is hidden before its WM_DESTROY, and told:
        // a child WM_SHOWWINDOW, and any window WM_WINDOWPOSCHANGING
        // (zeros, 0x0097) and WM_WINDOWPOSCHANGED (its rectangle,
        // 0x1897); WM_DESTROY finds it hidden. The active window then
        // hands the activation on (it gets WM_NCACTIVATE and WM_ACTIVATE,
        // the other window WM_WINDOWPOSCHANGING, WM_WINDOWPOSCHANGED and
        // its own), still before WM_DESTROY. (#860: Windows Server 2022
        // and 2025, run 50366315121.)
        // (The children of a window being destroyed, which is hidden
        // by then, go with none of these.)
        // (Nor does a window WM_SETREDRAW FALSE took WS_VISIBLE from: it
        // is hidden already as far as its style says, #2303.)
        let told = {
            let shared = ctx.shared.borrow();
            is_visible_chain(&shared.gui, hwnd) && shared.gui.window(hwnd).is_some_and(style_visible)
        };
        if child && told {
            send(ctx, memory, hwnd, WM_SHOWWINDOW, 0, 0);
        }
        let wp = scratch(ctx, 48);
        let view = crate::win32::x64::View::new(memory, &crate::win32::x64::WINDOWPOS, wp);
        if told {
            for (index, value) in [hwnd, 0, 0, 0, 0, 0, 0x97].iter().enumerate() {
                view.set(memory, index, *value);
            }
            send(ctx, memory, hwnd, WM_WINDOWPOSCHANGING, 0, wp);
        }
        if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            window.visible = false;
        }
        if child {
            invalidate_parent_area(&mut ctx.shared.borrow_mut().gui, parent, rect);
            if told {
                redraw::erase_parent_now(ctx, memory, parent);
            }
        }
        let device = {
            let shared = ctx.shared.borrow();
            shared.gui.window(hwnd).map(|w| (rtl::device_left(&shared.gui, w), w.y, w.width, w.height))
        };
        if let (true, Some((x, y, w, h))) = (told, device) {
            for (index, value) in [hwnd, 0, x as u32, y as u32, w as u32, h as u32, 0x1897 | shown_bits(child || with_owner, false)].iter().enumerate() {
                view.set(memory, index, *value);
            }
            send(ctx, memory, hwnd, WM_WINDOWPOSCHANGED, 0, wp);
        }
        free_scratch(ctx, wp);
        if !is_window(ctx, hwnd) {
            return true;
        }
    }
    // (Hidden by SetWindowPos while active, and active still, it hands the
    // activation on here too: #2392, msg2392.c `destroyed hidden`.)
    if !child && ctx.shared.borrow().gui.active_hwnd == hwnd {
        // (The window of this process active before it, #1812; one of
        // another process gets it once this one is gone, in
        // `finish_destroy`.)
        let next = {
            let shared = ctx.shared.borrow();
            let owner = shared.gui.window(hwnd).map_or(0, |w| w.owner);
            let fg = crate::win32::foreground::current();
            let had_foreground = fg.pid == shared.pid && fg.hwnd == hwnd;
            crate::win32::foreground::next_after(&shared.gui, shared.pid, hwnd, owner, had_foreground)
        };
        if let Some(crate::win32::foreground::Next::Own(next)) = next {
            activate_told(ctx, memory, next, 1, PosTold::Both);
        }
        if !is_window(ctx, hwnd) {
            return true;
        }
    }
    // Owned popups are destroyed first (once the window is hidden).
    let owned: Vec<u32> = {
        let shared = ctx.shared.borrow();
        shared
            .gui
            .windows
            .iter()
            .filter(|w| w.owner == hwnd && w.style & WS_CHILD == 0 && !super::ime::is_default(w))
            .map(|w| w.hwnd)
            .collect()
    };
    for popup in owned {
        destroy_window_as(ctx, memory, popup, true);
    }
    if !is_window(ctx, hwnd) {
        return true;
    }
    // WM_DESTROY to the window and then to every window inside it, a
    // parent before its children and the children front to back; then
    // WM_NCDESTROY to each, the children's before their parent's. The
    // windows inside get nothing else: no hiding, and their parents no
    // WM_PARENTNOTIFY (#882: Windows Server 2022 and 2025, windows-oracle
    // run 50393678413: T, H, C, G then H, G, C, T for a window T with a
    // hidden child H over a child C that has a child G).
    send_destroy(ctx, memory, hwnd);
    finish_destroy(ctx, memory, hwnd);
    // (An MDI child: the ids close up, #1057.)
    if let Some(client) = mdi_client.filter(|&client| is_window(ctx, client)) {
        mdi::child_gone(ctx, memory, client, hwnd);
    }
    true
}

/// The children of `parent` front to back: the last made is in front.
fn children_front_to_back(gui: &GuiState, parent: u32) -> Vec<u32> {
    let mut kids = children(gui, parent);
    kids.reverse();
    kids
}

/// WM_DESTROY to `hwnd`, then to its children (see [`destroy_window`]).
fn send_destroy(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if !is_window(ctx, hwnd) {
        return;
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        if shared.gui.capture == hwnd {
            shared.gui.capture = 0;
        }
    }
    // The clipboard's owner renders what it promised (WM_RENDERALLFORMATS)
    // before its WM_DESTROY, as on Windows.
    crate::win32::clipboard::window_destroyed(ctx, memory, hwnd);
    send(ctx, memory, hwnd, WM_DESTROY, 0, 0);
    let kids = children_front_to_back(&ctx.shared.borrow().gui, hwnd);
    for kid in kids {
        // (A popup a child owns goes before the child, whole.)
        let owned: Vec<u32> = ctx.shared.borrow().gui.windows.iter().filter(|w| w.owner == kid && w.style & WS_CHILD == 0 && !super::ime::is_default(w)).map(|w| w.hwnd).collect();
        for popup in owned {
            destroy_window_as(ctx, memory, popup, true);
        }
        send_destroy(ctx, memory, kid);
    }
}

/// WM_NCDESTROY to the children of `hwnd`, then to `hwnd`, each gone
/// after its own (see [`destroy_window`]).
fn finish_destroy(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some(child) = ctx.shared.borrow().gui.window(hwnd).map(|w| w.style & WS_CHILD != 0) else {
        return;
    };
    let kids = children_front_to_back(&ctx.shared.borrow().gui, hwnd);
    for kid in kids {
        finish_destroy(ctx, memory, kid);
    }
    // Its style is without WS_VISIBLE by WM_NCDESTROY: the windows inside
    // a destroyed window, which nothing hid, still have the bit in their
    // WM_DESTROY (#2303, vis2303.c `parent destroyed`: 50000000, then
    // 40000000).
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        (window.visible, window.redraw_off) = (false, false);
    }
    send(ctx, memory, hwnd, WM_NCDESTROY, 0, 0);
    let (was_active, was_focus, is_main, owner) = {
        let shared = ctx.shared.borrow();
        let focus_inside = shared.gui.focus_hwnd == hwnd
            || is_descendant(&shared.gui, shared.gui.focus_hwnd, hwnd);
        (
            shared.gui.active_hwnd == hwnd,
            focus_inside,
            shared.gui.main_hwnd == hwnd,
            shared.gui.window(hwnd).map(|w| w.owner).unwrap_or(0),
        )
    };
    destroy_window_record(ctx, hwnd);
    let had_foreground = !child && {
        let pid = ctx.shared.borrow().pid;
        crate::win32::foreground::window_gone(pid, hwnd)
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        if was_focus {
            shared.gui.focus_hwnd = 0;
        }
        if is_main {
            shared.gui.main_hwnd = 0;
        }
        shared.gui.mark_dirty();
    }
    if was_active {
        ctx.shared.borrow_mut().gui.active_hwnd = 0;
        activate_next(ctx, memory, hwnd, owner, had_foreground, PosTold::Nothing);
    }
}

/// The window activated when the active window `hwnd` (owned by `owner`)
/// is hidden or destroyed (Wine's `WINPOS_ActivateOtherWindow`): its
/// owner's top-level window if that can be activated, else the topmost
/// window that can (on show, enabled, not a menu), else none. (Owned by a
/// window that is still disabled, it is not the owner: a modal dialog's
/// owner is enabled again before the dialog goes.) Only a window that was
/// active once: Windows passes over windows never activated (shown with
/// SW_SHOWNOACTIVATE), even right below (measured, sendmsg.c `after`,
/// notes/sendmsg-1812.md; #1832).
pub fn other_window(gui: &GuiState, hwnd: u32, owner: u32) -> Option<u32> {
    let can_activate = |w: &GuestWindow| can_take_activation(w, hwnd) && was_activated(w);
    if owner != 0 {
        let top = gui.top_level_for(owner).unwrap_or(owner);
        if gui.window(top).is_some_and(|w| can_activate(w)) {
            return Some(top);
        }
    }
    gui.windows.iter().rev().find(|w| can_activate(w) && !w.minimized).map(|w| w.hwnd)
}

/// The property a top-level window gets as it is first activated.
pub const ACTIVATED_PROP: &str = "otw_activated";

/// Whether top-level window `w` was ever the active window.
pub fn was_activated(w: &GuestWindow) -> bool {
    w.props.iter().any(|(name, _)| name == ACTIVATED_PROP)
}

/// Whether window `w` can be activated in place of `hwnd`, which goes: a
/// top-level window on show and enabled, not WS_EX_NOACTIVATE nor a menu.
pub fn can_take_activation(w: &GuestWindow, hwnd: u32) -> bool {
    !w.disabled && owner_can_take_activation(w, hwnd)
}

/// [`can_take_activation`] for the window that owns `hwnd`, which goes: it
/// is activated disabled too. A program that disables its window itself
/// while another process shows a dialog owned by it (Firefox, whose
/// dialogs are its utility process's) enables it only after the dialog
/// went: Windows gives it the activation, the focus and the foreground
/// all the same (#3080; measured, notes/fgpass3081.md: pre-msgbox,
/// pre-box, pre-file).
pub fn owner_can_take_activation(w: &GuestWindow, hwnd: u32) -> bool {
    const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
    w.hwnd != hwnd && (w.parent == 0 || w.style & WS_CHILD == 0) && w.visible && w.ex_style & WS_EX_NOACTIVATE == 0 && w.class != "#32768"
}

/// The active window `hwnd` (owned by `owner`) went, `foreground`: it had
/// the foreground. The next is activated (`foreground::next_after`): this
/// process's at once, another's by its process.
pub(super) fn activate_next(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, owner: u32, foreground: bool, told: PosTold) {
    let next = {
        let shared = ctx.shared.borrow();
        crate::win32::foreground::next_after(&shared.gui, shared.pid, hwnd, owner, foreground)
    };
    if foreground && std::env::var_os("OTW_TRACE_INPUT").is_some() {
        eprintln!("[input] foreground window {hwnd:#x} (owner {owner:#x}) went: next {next:x?}");
    }
    match next {
        Some(crate::win32::foreground::Next::Own(next)) => activate_told(ctx, memory, next, 1, told),
        Some(crate::win32::foreground::Next::Other { pid, hwnd: window }) => {
            ctx.shared.borrow_mut().gui.active_hwnd = 0;
            // (Its owner is told so: it takes the foreground disabled too.)
            let how = if window == owner { crate::win32::foreground::HAND_ON_OWNER } else { crate::win32::foreground::HAND_ON };
            crate::win32::kobj::with(|k| crate::win32::xmsg::queue_activate(k, pid, window, how));
        }
        None => ctx.shared.borrow_mut().gui.active_hwnd = 0,
    }
}
