//! Input routing: raw input made into messages for the windows it is for.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Input routing ────────────────────────────────────────────────────────

/// The MK_ flags of a mouse message made now (the keyboard's state as
/// the button or move happened).
pub fn key_flags(gui: &GuiState) -> u32 {
    let keys = &gui.async_keys;
    let mut flags = 0;
    if keys[0x01] & 0x80 != 0 {
        flags |= 0x1;
    }
    if keys[0x02] & 0x80 != 0 {
        flags |= 0x2;
    }
    if keys[0x10] & 0x80 != 0 {
        flags |= 0x4;
    }
    if keys[0x11] & 0x80 != 0 {
        flags |= 0x8;
    }
    if keys[0x04] & 0x80 != 0 {
        flags |= 0x10;
    }
    flags
}

/// The enabled top-level window that should receive input instead of a
/// window disabled by a modal dialog.
pub fn modal_popup_for(gui: &GuiState, top: u32) -> Option<u32> {
    gui.windows
        .iter()
        .rev()
        .find(|w| {
            if !w.visible || w.style & WS_CHILD != 0 || w.disabled || w.owner == 0 {
                return false;
            }
            let mut cur = w.owner;
            for _ in 0..16 {
                if cur == top {
                    return true;
                }
                cur = match gui.window(cur) {
                    Some(owner) if owner.owner != 0 => owner.owner,
                    _ => break,
                };
            }
            false
        })
        .map(|w| w.hwnd)
}

/// Update the foreground when the user presses a mouse button on `hwnd` of
/// `pid` (#3082; `frame883-windows.txt` line 653): an enabled window takes
/// it; a disabled one hands it to its enabled modal popup (in `pid` or
/// another process, asking that process to activate it), or leaves the
/// foreground as it was when no popup owns it.
pub fn click_foreground(pid: u32, hwnd: u32, disabled: bool, own_popup: Option<u32>) {
    if !disabled {
        crate::win32::foreground::set_by_user(pid, hwnd);
    } else if let Some(popup) = own_popup {
        crate::win32::foreground::set_by_user(pid, popup);
    } else if let Some((popup_pid, popup)) = crate::win32::zorder::foreign_modal_popup(hwnd) {
        crate::win32::foreground::set_by_user(popup_pid, popup);
        if popup_pid != pid {
            crate::win32::kobj::with(|k| crate::win32::xmsg::queue_activate(k, popup_pid, popup, 1));
        }
    }
}

/// GetKeyState's answer for a key whose state byte is `state`: the SHORT
/// 0xFF80 when it is down (the byte's 0x80 sign-extended, as Windows
/// gives it), with bit 0 when it is toggled on. Programs test either bit:
/// Qt's key mapper asks `GetKeyState(VK_LCONTROL) & 0x80`, and with only
/// 0x8000 set it saw no Ctrl, Alt or Shift held at all (#34): Ctrl+S
/// typed an S and Alt+F4 never reached DefWindowProc.
pub(super) fn key_state_value(state: u8) -> u32 {
    (if state & 0x80 != 0 { 0xFFFF_FF80 } else { 0 }) | (state & 1) as u32
}

/// The process reads its key state (GetKeyState, GetKeyboardState): when
/// it is not the foreground's and no key input waits for it, the state is
/// the keyboard's (`keystate::held::before_reading`, #2088).
pub(super) fn keys_before_reading(ctx: &ApiContext) {
    // (A process whose foreground window went and that has made no other
    // yet has none: its keys are the keyboard's too, #3007.)
    let foreground = Some(crate::win32::foreground::current()).filter(|fg| fg.hwnd != 0).map_or(0, |fg| fg.pid);
    let mut shared = ctx.shared.borrow_mut();
    let pid = shared.pid;
    crate::win32::keystate::held::before_reading(&mut shared.gui, pid, foreground);
}

/// A key message's lParam for `vk` pressed once: repeat count 1, the
/// key's scan code in bits 16-23 (programs such as Qt's look their key
/// map up by it) and bit 24 for the keys of the extended set (the
/// separate arrow and editing keys, keypad /, the logo keys). Alt, release
/// and previous-state bits are the caller's.
pub fn key_lparam(vk: u32) -> u32 {
    // (The left and right Shift, Ctrl and Alt: each side's key, #830.)
    let scan = match vk {
        0xA0 => 0x2A,
        0xA1 => 0x36,
        0xA2 | 0xA3 => 0x1D,
        0xA4 | 0xA5 => 0x38,
        // (The logo and menu keys: E0 5B, E0 5C, E0 5D.)
        0x5B..=0x5D => vk,
        _ => crate::win32::xp_user::scan_of(vk) & 0xFF,
    };
    let extended = matches!(vk, 0x21..=0x28 | 0x2C | 0x2D | 0x2E | 0x5B..=0x5D | 0x6F | 0x90 | 0xA3 | 0xA5);
    1 | scan << 16 | u32::from(extended) << 24
}

/// Convert one raw input event into a queued message. Returns `true` when a
/// message was produced.
pub fn route_input(ctx: &ApiContext, memory: &mut dyn GuestMemory, event: RawInput) -> bool {
    match event {
        RawInput::Move { x, y } | RawInput::Button { x, y, .. } => {
            ctx.shared.borrow_mut().gui.cursor = (x, y);
            let (button, down) = match event {
                RawInput::Button { button, down, .. } => (Some(button), down),
                _ => (None, false),
            };
            // The keyboard's state now; GetKeyState's follows when the
            // program takes the button's message (`keystate::taken`,
            // keys2088.c, #2097).
            let vk = button.map(|button| [0x01u32, 0x02, 0x04][button.min(2) as usize]);
            if let Some(vk) = vk {
                crate::win32::keystate::routed(&mut ctx.shared.borrow_mut().gui, vk, down);
            }
            // RIDEV_NOLEGACY: the mouse's raw input alone (#1612); no
            // message to take, GetKeyState follows at once.
            if crate::win32::rawinput::no_legacy(ctx, true) {
                if let Some(vk) = vk {
                    crate::win32::keystate::no_message(&mut ctx.shared.borrow_mut().gui, vk, down);
                }
                return false;
            }
            let capture = ctx.shared.borrow().gui.capture;
            let captured = capture != 0 && is_window(ctx, capture);
            let (target, hit) = if captured {
                (capture, HTCLIENT)
            } else {
                if top_level_at(&ctx.shared.borrow().gui, x, y).is_none() {
                    // Over none of its windows (#699).
                    pointer_gone(&mut ctx.shared.borrow_mut().gui);
                    crate::win32::rawinput::pointer::left(&mut ctx.shared.borrow_mut());
                    return false;
                }
                match under_point(ctx, memory, x, y, None) {
                    Under::Window(target, hit) => (target, hit),
                    Under::Nothing | Under::Foreign(_) => return false,
                    Under::Disabled(top) => {
                        // Over a window a modal dialog disabled: the arrow
                        // (as DefWindowProc gives for HTERROR).
                        ctx.shared.borrow_mut().gui.shown.set_cursor_handle(crate::win32::cursor::Shape::Arrow.handle());
                        if button.is_some() && down {
                            if let Some(popup) = modal_popup_for(&ctx.shared.borrow().gui, top) {
                                activate(ctx, memory, popup, 2);
                            } else if let Some((popup_pid, popup)) = crate::win32::zorder::foreign_modal_popup(top) {
                                crate::win32::foreground::set_by_user(popup_pid, popup);
                                let me = ctx.shared.borrow().pid;
                                if popup_pid != me {
                                    crate::win32::kobj::with(|k| crate::win32::xmsg::queue_activate(k, popup_pid, popup, 1));
                                } else {
                                    activate(ctx, memory, popup, 2);
                                }
                            }
                        }
                        return false;
                    }
                }
            };
            let msg_base = match (button, down) {
                (None, _) => 0,
                (Some(0), true) => 1,
                (Some(0), false) => 2,
                (Some(1), true) => 4,
                (Some(1), false) => 5,
                (Some(_), true) => 7,
                (Some(_), false) => 8,
            };
            // A window that has the point but says HTNOWHERE or HTERROR is
            // asked for the cursor and gets no mouse message (#2710).
            if !captured && matches!(hit, HTNOWHERE | HTERROR) {
                let _ = send(ctx, memory, target, WM_SETCURSOR, target, make_long(hit, (WM_MOUSEMOVE + msg_base) as i32));
                let mut shared = ctx.shared.borrow_mut();
                let now = shared.ticks();
                pointer_moved(&mut shared.gui, target, hit, x, y, now);
                if let Some(vk) = vk {
                    crate::win32::keystate::no_message(&mut shared.gui, vk, down);
                }
                return false;
            }
            if down && button.is_some() {
                // Mouse activation.
                let top = ctx
                    .shared
                    .borrow()
                    .gui
                    .top_level_for(target)
                    .unwrap_or(target);
                let active = ctx.shared.borrow().gui.active_hwnd;
                let is_menu = ctx
                    .shared
                    .borrow()
                    .gui
                    .window(top)
                    .map(|w| w.class == "#32768")
                    .unwrap_or(false);
                // A press on a child tells its parent first, and the
                // parent's parent, up to the top-level window
                // (WM_PARENTNOTIFY with the button's message and the
                // pointer's place in that window): before
                // WM_MOUSEACTIVATE. #882, run 50393678413.
                let mut at = target;
                loop {
                    let up = {
                        let shared = ctx.shared.borrow();
                        shared.gui.window(at).filter(|w| w.style & WS_CHILD != 0 && w.ex_style & WS_EX_NOPARENTNOTIFY == 0 && w.parent != 0).map(|w| (w.parent, rtl::screen_to_client(&shared.gui, w.parent, x, y)))
                    };
                    let Some((parent, (px, py))) = up else { break };
                    send(ctx, memory, parent, WM_PARENTNOTIFY, WM_MOUSEMOVE + msg_base, make_long(px, py));
                    at = parent;
                }
                // (WM_MOUSEACTIVATE for a press on a child window, in the
                // active window too: #882, run 50393678413. A press on
                // the active top-level window itself asks nothing: #895,
                // run 50468784227.)
                if !is_menu && (top != active || target != top) {
                    let result = send(
                        ctx,
                        memory,
                        target,
                        WM_MOUSEACTIVATE,
                        top,
                        make_long(hit, (WM_MOUSEMOVE + msg_base) as i32),
                    );
                    if top != active && result != 3 && result != 4 {
                        activate(ctx, memory, top, 2);
                    }
                    if result == 4 || result == 2 {
                        return false;
                    }
                }
            }
            // While a window has the mouse captured, the cursor is left as
            // it is (Windows sends no WM_SETCURSOR then).
            if !captured {
                let _ = send(
                    ctx,
                    memory,
                    target,
                    WM_SETCURSOR,
                    target,
                    make_long(hit, (WM_MOUSEMOVE + msg_base) as i32),
                );
            }
            let mut shared = ctx.shared.borrow_mut();
            let now = shared.ticks();
            pointer_moved(&mut shared.gui, target, hit, x, y, now);
            let flags = key_flags(&shared.gui);
            if button.is_some() && std::env::var_os("OTW_TRACE_INPUT").is_some() {
                let class = shared.gui.window(target).map(|w| w.class.clone()).unwrap_or_default();
                eprintln!("[input] button {:?} {} at {x},{y} -> {target:#x} {class:?} hit {hit} (captured {captured}, flags {flags:#x}, thread {})", button, if down { "down" } else { "up" }, memory.current_thread());
            }
            let mut message = if hit == HTCLIENT {
                // (A mirrored window's x from its right edge, #811.)
                let (cx, cy) = rtl::screen_to_client(&shared.gui, target, x, y);
                GuestMessage {
                    hwnd: target,
                    message: WM_MOUSEMOVE + msg_base,
                    wparam: flags,
                    lparam: make_long(cx, cy),
                }
            } else {
                GuestMessage {
                    hwnd: target,
                    message: WM_NCMOUSEMOVE + msg_base,
                    wparam: hit as u32,
                    lparam: make_long(x, y),
                }
            };
            if down && button.is_some() {
                let now = shared.ticks();
                let (last_hwnd, last_msg, lx, ly, time) = shared.gui.last_click;
                let class_dbl = {
                    let class = shared
                        .gui
                        .window(target)
                        .map(|w| w.class.clone())
                        .unwrap_or_default();
                    shared
                        .gui
                        .classes
                        .iter()
                        .find(|c| c.name.eq_ignore_ascii_case(&class))
                        .map(|c| c.style & 0x8 != 0)
                        .unwrap_or(false)
                };
                let double = last_hwnd == target
                    && last_msg == message.message
                    && (x - lx).abs() <= 4
                    && (y - ly).abs() <= 4
                    && now.saturating_sub(time) <= super::session_small::double_click_time() as _;
                if double && (class_dbl || hit != HTCLIENT) {
                    message.message += 2;
                    shared.gui.last_click = (0, 0, 0, 0, 0);
                } else {
                    shared.gui.last_click = (target, message.message, x, y, now);
                }
            }
            if message.message == WM_MOUSEMOVE || message.message == WM_NCMOUSEMOVE {
                // Coalesce consecutive moves to the same window.
                if let Some(last) = shared.gui.queue.back_mut() {
                    if last.hwnd == message.hwnd && last.message == message.message {
                        *last = message;
                        return true;
                    }
                }
            }
            shared.gui.message_pos = (x, y);
            // (EnableMouseInPointer: a pointer message in its place, #1612.)
            let messages = crate::win32::rawinput::pointer::messages(&mut shared, message, (x, y), hit == HTCLIENT);
            if let Some(vk) = vk.filter(|_| !messages.iter().any(|m| crate::win32::keystate::button_of(m).is_some())) {
                crate::win32::keystate::no_message(&mut shared.gui, vk, down);
            }
            shared.gui.queue.extend(messages);
            true
        }
        RawInput::Wheel { x, y, delta, horizontal } => {
            // To the window under the pointer (Windows' "scroll inactive
            // windows when I hover over them"), whichever window has the
            // mouse captured (#998: Windows Server 2022 and 2025,
            // user940.c `994`, run 50504955567: SetCapture(A), the wheel
            // over B is B's; a dropped combo list's capture, over the
            // field the combo's, over the dialog the dialog's); over no
            // window of the program, none. DefWindowProc passes it up to
            // the parents. The windows there are asked as for a move, a
            // disabled top-level window has it too (#2710).
            let target = match under_point(ctx, memory, x, y, None) {
                Under::Window(target, _) | Under::Disabled(target) => target,
                Under::Nothing | Under::Foreign(_) => return false,
            };
            let mut shared = ctx.shared.borrow_mut();
            let capture = shared.gui.capture;
            let flags = key_flags(&shared.gui);
            if std::env::var_os("OTW_TRACE_INPUT").is_some() {
                let class = shared.gui.window(target).map(|w| w.class.clone()).unwrap_or_default();
                eprintln!("[input] wheel {delta} at {x},{y} -> {target:#x} {class:?} (capture {capture:#x}, focus {:#x}, thread {})", shared.gui.focus_hwnd, memory.current_thread());
            }
            if crate::win32::rawinput::registry::no_legacy(shared.pid, 2) {
                return false;
            }
            shared.gui.message_pos = (x, y);
            let message = GuestMessage {
                hwnd: target,
                message: if horizontal { WM_MOUSEHWHEEL } else { WM_MOUSEWHEEL },
                wparam: (delta.clamp(-32768, 32767) as i16 as u16 as u32) << 16 | flags,
                lparam: make_long(x, y),
            };
            for message in crate::win32::rawinput::pointer::messages(&mut shared, message, (x, y), true) {
                shared.gui.queue.push_back(message);
            }
            true
        }
        // The user switched the layout: a request for the window with the
        // keyboard, in order with the keys (DefWindowProc takes it,
        // `kbdapi`). Without a window, the program just has it.
        RawInput::Layout { hkl, flags, from } => {
            let mut shared = ctx.shared.borrow_mut();
            let target = if shared.gui.focus_hwnd != 0 { shared.gui.focus_hwnd } else { shared.gui.active_hwnd };
            if target == 0 || shared.gui.window(target).is_none() {
                shared.gui.keyboard_layout = hkl;
                shared.gui.shown.set_layout(hkl);
                return false;
            }
            // Until it answers, it types in the one it had (#692): one
            // that refuses keeps it, though the system's moved on.
            if shared.gui.keyboard_layout == 0 {
                shared.gui.keyboard_layout = if from != 0 { from } else { crate::win32::kbdlayout::current() };
            }
            shared.gui.queue.push_back(GuestMessage { hwnd: target, message: crate::win32::kbdapi::WM_INPUTLANGCHANGEREQUEST, wparam: flags, lparam: hkl });
            true
        }
        RawInput::Key { vk, down, ch, origin, given } => {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.last_key_down = None;
            // The program's layout: the key's scan code is where it has
            // the key (#694), and a key the desktop typed ahead in another
            // one (a switch the program refused, #702) is its again.
            let hkl = match shared.gui.keyboard_layout {
                0 => crate::win32::kbdlayout::current(),
                hkl => hkl,
            };
            // A dead key there leaves its accent for the next key, which
            // takes it even when the desktop types in the program's layout
            // again by then (#715).
            let (vk, chars, dead) = match origin {
                Some(origin) if origin.hkl != hkl || shared.gui.retyped_dead != 0 => {
                    let mut pending = shared.gui.retyped_dead;
                    let typed = crate::win32::kbdapi::retype(hkl, origin, vk, down, ch, &mut pending);
                    shared.gui.retyped_dead = pending;
                    // The desktop's accent of a dead key typed again here.
                    let Some(typed) = typed else { return false };
                    (typed.vk, typed.chars, typed.dead)
                }
                _ => (vk, ch.into_iter().collect(), None),
            };
            // The keyboard's state now; GetKeyState's follows when the
            // program takes the message (`keystate`). A left or right
            // Shift, Ctrl or Alt is VK_SHIFT, VK_CONTROL or VK_MENU in its
            // message, its side in the lParam (#830).
            let key = vk & 0xFF;
            let vk = crate::win32::keystate::generic(key);
            let was_down = vk != 0 && shared.gui.async_keys[vk as usize] & 0x80 != 0;
            let alt_before = shared.gui.async_keys[0x12] & 0x80 != 0;
            crate::win32::keystate::routed(&mut shared.gui, key, down);
            crate::win32::keystate::held::alt_with_key(&mut shared.gui.alt_with_key, alt_before, vk, down);
            // Alt let go here though it went down for another program
            // (which closed, or lost the keyboard, under it): whether a
            // key went down with it is the keyboard's to say (keys2058.c:
            // the window behind got WM_KEYUP for the Alt of the Alt+F4 that
            // closed the one in front), not what this program saw (#3007).
            if !down && vk == 0x12 && !alt_before {
                if let Some(held) = crate::win32::keystate::held::now() {
                    shared.gui.alt_with_key = held.alt_with_key;
                }
            }
            // (A hot key taken under Alt was a key pressed under it, #2438.)
            if !down && vk == 0x12 && crate::win32::hotkey::alt_had_hot_key() {
                shared.gui.alt_with_key = true;
            }
            // RIDEV_NOLEGACY: the keyboard's raw input alone (#1612).
            if crate::win32::rawinput::registry::no_legacy(shared.pid, 6) {
                return false;
            }
            let alt = shared.gui.async_keys[0x12] & 0x80 != 0;
            let ctrl = shared.gui.async_keys[0x11] & 0x80 != 0;
            let target = if shared.gui.focus_hwnd != 0 {
                shared.gui.focus_hwnd
            } else {
                shared.gui.active_hwnd
            };
            if std::env::var_os("OTW_TRACE_INPUT").is_some() {
                let class = shared.gui.window(target).map(|w| w.class.clone()).unwrap_or_default();
                eprintln!("[input] key {vk:#x} {} -> {target:#x} {class:?} (thread {})", if down { "down" } else { "up" }, memory.current_thread());
            }
            if target == 0 {
                // No window to take it: no message comes of it, and the
                // state GetKeyState gives follows at once. (On Windows a
                // thread with no window reads the keyboard's, keys2088.c.)
                // The Alt of an Alt+N that closed a program's only window
                // stayed down for the window it made next (#3007).
                crate::win32::keystate::no_message(&mut shared.gui, key, down);
                return false;
            }
            // A system key: one typed with Alt held and Ctrl not (as the
            // keys are after it: Ctrl let go under Alt is WM_SYSKEYUP, Alt
            // pressed under Ctrl WM_KEYDOWN), and F10. Alt's own release is
            // one only when no other key went down since it did (the menu
            // bar's); after Alt+F4, Alt+X or Alt then Ctrl it is WM_KEYUP.
            // Measured, keys2058.c's round 2077 (#2077).
            // (With Ctrl held too: Ctrl, Alt, Alt let go is WM_SYSKEYUP,
            // altmenu2286.c, #2287; WM_KEYUP after a key pressed under
            // both, a hot key's too, hotkey2438.c, #2438.)
            let alt_alone_up = vk == 0x12 && !down && !shared.gui.alt_with_key;
            let sys = (alt && !ctrl) || vk == 0x79 || alt_alone_up;
            if down && vk != 0x12 && vk != 0x79 {
                shared.gui.alt_alone = false;
            }
            let message = match (down, sys) {
                (true, false) => WM_KEYDOWN,
                (false, false) => WM_KEYUP,
                (true, true) => WM_SYSKEYDOWN,
                (false, true) => WM_SYSKEYUP,
            };
            // (A key a program typed: the scan code and extended flag it
            // gave, #848. Bit 30 is whether the message's virtual key was
            // down as the key was typed, #2577; virtual key 0 has no
            // state.)
            let mut lparam = crate::win32::kbdapi::key_lparam_given(hkl, key, given);
            if alt {
                lparam |= 1 << 29;
            }
            if was_down {
                lparam |= 1 << 30;
            }
            if !down {
                lparam |= 1 << 31;
            }
            let message = GuestMessage { hwnd: target, message, wparam: vk, lparam };
            shared.gui.queue.push_back(message);
            shared.gui.last_key_down = down.then_some(event);
            // What the message does not say waits with it. A key a
            // program typed: GetKeyState's left or right Shift, Ctrl or
            // Alt goes by the flag, which the lParam need not tell. A
            // key-down: which key press it is; its characters wait under
            // it, told from the next key's by it whatever scan code both
            // have (none, as programs often type them).
            let side = given.and_then(|(_, extended)| crate::win32::keystate::given_side(key, extended));
            if down {
                shared.gui.key_presses = shared.gui.key_presses.wrapping_add(1).max(1);
            }
            let key = if down { shared.gui.key_presses } else { 0 };
            crate::win32::keystate::queued(&mut shared.gui, &message, side, key);
            if down {
                let char_message = if sys { WM_SYSCHAR } else { WM_CHAR };
                for ch in chars {
                    let msg = GuestMessage { hwnd: target, message: char_message, wparam: ch, lparam };
                    shared.gui.pending_chars.push_back(crate::win32::PendingChar { msg, key });
                }
                // A dead key: WM_DEADCHAR (WM_SYSDEADCHAR) with its accent.
                if let Some(accent) = dead {
                    let msg = GuestMessage { hwnd: target, message: if sys { WM_SYSDEADCHAR } else { WM_DEADCHAR }, wparam: accent, lparam };
                    shared.gui.pending_chars.push_back(crate::win32::PendingChar { msg, key });
                }
                // No character told with it: TranslateMessage makes them
                // of the key state as of the message (`chars_of_key_state`).
                if shared.gui.pending_chars.back().is_none_or(|c| c.key != key) && origin.is_none() && vk != 0xE7 {
                    let later = if given.is_some() { CHARS_LATER } else { CTRL_CHAR_LATER };
                    let msg = GuestMessage { hwnd: target, message: later, wparam: vk, lparam };
                    // (Those of keys that never became messages taken.)
                    if shared.gui.later_chars.len() >= 256 {
                        shared.gui.later_chars.pop_front();
                    }
                    shared.gui.later_chars.push_back(crate::win32::PendingChar { msg, key });
                }
            }
            true
        }
    }
}

/// Drop the characters a key typed into `hwnd` left for TranslateMessage
/// (its scan code in `lparam`): the key's message was refused by a
/// WH_KEYBOARD hook (#801).
pub fn drop_key_chars(gui: &mut crate::win32::GuiState, hwnd: u32, lparam: u32) {
    // (The key-down taken from the input: that key press's.)
    if let Some(press) = crate::win32::keystate::translated(gui, hwnd, Some(lparam)) {
        gui.pending_chars.retain(|m| m.key != press);
        gui.later_chars.retain(|m| m.key != press);
        return;
    }
    let same = |m: &crate::win32::PendingChar| m.hwnd == hwnd && m.lparam & 0x00FF_0000 == lparam & 0x00FF_0000;
    if let Some(position) = gui.pending_chars.iter().position(same) {
        // (That key press's: not the next key's with the same scan code.)
        let key = gui.pending_chars[position].key;
        while gui.pending_chars.get(position).is_some_and(|m| m.key == key && same(m)) {
            gui.pending_chars.remove(position);
        }
    }
}

/// A key-down that came without characters waits as one of these
/// (`GuiState::later_chars`, its virtual key in the wParam) for what
/// TranslateMessage makes of the key with the thread's key state as it is
/// asked (Windows' rule: GetKeyState's, which follows the key messages
/// taken), not the keyboard's as the key was typed. A key a program
/// typed (SendInput, keybd_event): whatever it types in the program's
/// layout. Ctrl, then A in one burst types 0x01, Shift, then A an 'A',
/// though neither modifier had become a message when the A was typed
/// (#2136). (No real message is above 0xFFFF.)
pub const CHARS_LATER: u32 = 0x1_0000;
/// The same for a key that came without characters from the headless
/// runner's script (`k vk`, whose characters the script names) or the
/// desktop: only the control character Ctrl held without Alt makes
/// (`kbdapi::translate`'s, the layout's: Ctrl+A 0x01), and the system
/// character Alt held without Ctrl makes (Alt+F: WM_SYSCHAR 'f', with
/// Shift 'F'; windows-oracle altkeys2233.c). The script's
/// `kd 17; k 65; ku 17` selects all in an edit as Ctrl+A typed does
/// (#2136), and its `kd 18; k 70; ku 18` opens a File menu as Alt+F typed
/// does (#2233: Firefox's opened only when the script named the 'f').
pub const CTRL_CHAR_LATER: u32 = 0x1_0001;

/// The characters `waiting` stands for: itself, or for one of
/// [`CHARS_LATER`] and [`CTRL_CHAR_LATER`], WM_CHAR (WM_SYSCHAR with Alt
/// held and Ctrl not) of each UTF-16 unit the key types with `gui`'s key
/// state now (a dead key: none, as before #2136).
pub fn chars_of_key_state(gui: &crate::win32::GuiState, waiting: GuestMessage) -> Vec<GuestMessage> {
    if waiting.message != CHARS_LATER && waiting.message != CTRL_CHAR_LATER {
        return vec![waiting];
    }
    let held = |vk: usize| gui.keys[vk] & 0x80 != 0;
    let (ctrl, alt) = (held(0x11), held(0x12));
    // (Ctrl alone or Alt alone: with neither the script names the
    // character, and with both the key types none.)
    if waiting.message == CTRL_CHAR_LATER && ctrl == alt {
        return Vec::new();
    }
    let hkl = match gui.keyboard_layout {
        0 => crate::win32::kbdlayout::current(),
        hkl => hkl,
    };
    let (units, typed) = crate::win32::kbdapi::translate(hkl, waiting.wparam, (waiting.lparam >> 16) & 0xFF, &gui.keys, &mut 0);
    if typed != 1 {
        return Vec::new();
    }
    let message = if alt && !ctrl { WM_SYSCHAR } else { WM_CHAR };
    units.into_iter().map(|unit| GuestMessage { message, wparam: u32::from(unit), ..waiting }).collect()
}

/// TranslateMessage's work for a key message of `hwnd` (with `lparam`, its
/// scan code; None: any key of the window's): the characters the key
/// typed, next in the queue: one, or a dead key's accent and the
/// character that did not go with it (#715). Whether there were any.
pub fn post_key_chars(gui: &mut crate::win32::GuiState, hwnd: u32, lparam: Option<u32>) -> bool {
    // The key-down the program took from the input: the characters of
    // that key press, whichever others wait (an earlier key's that were
    // never asked for; the next key's, with the same scan code or none).
    if let Some(press) = crate::win32::keystate::translated(gui, hwnd, lparam) {
        let waiting = gui.pending_chars.iter().chain(gui.later_chars.iter()).filter(|m| m.key == press).map(|m| m.msg);
        let chars: Vec<GuestMessage> = waiting.collect::<Vec<_>>().into_iter().flat_map(|m| chars_of_key_state(gui, m)).collect();
        gui.pending_chars.retain(|m| m.key != press);
        gui.later_chars.retain(|m| m.key != press);
        for &message in chars.iter().rev() {
            gui.posted.push_front(message);
        }
        return !chars.is_empty();
    }
    let same = |m: &crate::win32::PendingChar, lparam: Option<u32>| m.hwnd == hwnd && lparam.is_none_or(|l| m.lparam & 0x00FF_0000 == l & 0x00FF_0000);
    let Some(position) = gui.pending_chars.iter().position(|m| same(m, lparam)) else {
        return false;
    };
    let first = gui.pending_chars.remove(position).expect("found");
    let mut chars = vec![first];
    // The key's others: right behind it, from the same key press (the
    // next key's are its own, though a program's SendInput gave both the
    // same scan code, or none, #848).
    while gui.pending_chars.get(position).is_some_and(|m| m.key == first.key && same(m, Some(first.lparam))) {
        chars.push(gui.pending_chars.remove(position).expect("found"));
    }
    for message in chars.into_iter().rev() {
        gui.posted.push_front(message.msg);
    }
    true
}
