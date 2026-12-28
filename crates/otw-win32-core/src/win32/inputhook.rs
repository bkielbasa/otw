//! The hooks input goes past (#801, #802): WH_KEYBOARD and WH_MOUSE for a
//! key or mouse message a thread takes from its input queue, their
//! low-level forms (WH_KEYBOARD_LL, WH_MOUSE_LL) for raw input before it
//! is anything, and WH_MSGFILTER / WH_SYSMSGFILTER for each message a
//! modal loop of the system's takes: a dialog box's (MSGF_DIALOGBOX), a
//! menu's (MSGF_MENU), a scroll bar's (MSGF_SCROLLBAR) and a window being
//! moved or sized (MSGF_SIZE), as Windows (and Wine's win32u message.c,
//! hook.c, menu.c, scroll.c, defwnd.c and user32 dialog.c) calls them.
//!
//! Each starts with a look at the (usually empty) hook list: with no such
//! hook the input path does nothing more.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::user::{self, call_hooks, hooked, HTCLIENT};
use crate::win32::{ApiContext, GuestMemory, GuestMessage, GuiState, RawInput};

pub const WH_MSGFILTER: i32 = -1;
pub const WH_KEYBOARD: i32 = 2;
pub const WH_CBT: i32 = 5;
pub const WH_SYSMSGFILTER: i32 = 6;
pub const WH_MOUSE: i32 = 7;
pub const WH_KEYBOARD_LL: i32 = 13;
pub const WH_MOUSE_LL: i32 = 14;

pub const HC_ACTION: u32 = 0;
pub const HC_NOREMOVE: u32 = 3;

pub const HCBT_MOVESIZE: u32 = 0;
pub const HCBT_CLICKSKIPPED: u32 = 6;
pub const HCBT_KEYSKIPPED: u32 = 7;

pub const MSGF_DIALOGBOX: u32 = 0;
pub const MSGF_MENU: u32 = 2;
/// A window moved by the mouse (its caption dragged) hands out its
/// thread's posted messages and timers with MSGF_MOVE, one sized by the
/// mouse or moved or sized by the keys with MSGF_SIZE (#1664, run
/// 51338294033).
pub const MSGF_MOVE: u32 = 3;
/// Wine's (and Windows') move/size loop gives MSGF_SIZE for both.
pub const MSGF_SIZE: u32 = 4;
pub const MSGF_SCROLLBAR: u32 = 5;

const WM_NCMOUSEFIRST: u32 = 0x00A0;
const WM_NCMOUSELAST: u32 = 0x00AD;
const WM_MOUSEFIRST: u32 = 0x0200;
const WM_MOUSELAST: u32 = 0x020E;

/// MOUSEHOOKSTRUCTEX (pt, hwnd, wHitTestCode, dwExtraInfo, mouseData).
const MOUSEHOOKSTRUCTEX: crate::win32::x64::Layout = {
    use crate::win32::x64::F::{D, P};
    crate::win32::x64::Layout::new(&[D, D, P, D, P, D])
};
/// The hook a message taken from the input queue goes past: WH_KEYBOARD
/// for a key's (not its characters, which TranslateMessage posts),
/// WH_MOUSE for the mouse's, client or not.
pub fn input_hook_kind(message: u32) -> Option<i32> {
    match message {
        user::WM_KEYDOWN | user::WM_KEYUP | user::WM_SYSKEYDOWN | user::WM_SYSKEYUP => Some(WH_KEYBOARD),
        WM_NCMOUSEFIRST..=WM_NCMOUSELAST | WM_MOUSEFIRST..=WM_MOUSELAST => Some(WH_MOUSE),
        _ => None,
    }
}

/// Whether `thread` has a hook of `kind` (its own or one for every
/// thread), looked at inside a borrow of the state.
pub fn has_hook(gui: &GuiState, thread: u32, kind: i32) -> bool {
    !gui.hooks.is_empty() && gui.hooks.iter().any(|h| h.kind == kind && h.proc_va != 0 && (h.thread == 0 || h.thread == thread))
}

/// Whether the input message `message` taken from the queue must first go
/// past one of `thread`'s WH_KEYBOARD or WH_MOUSE hooks.
pub fn input_hooked(gui: &GuiState, thread: u32, message: u32) -> bool {
    !gui.hooks.is_empty() && input_hook_kind(message).is_some_and(|kind| has_hook(gui, thread, kind))
}

/// WH_KEYBOARD or WH_MOUSE for `message`, which GetMessage or
/// PeekMessage takes (`remove`: PM_REMOVE, HC_ACTION; else HC_NOREMOVE)
/// from the input queue. Whether a hook refused it (answered nonzero):
/// then the caller drops it from the queue, PM_NOREMOVE or not, and the
/// thread's WH_CBT hooks have had HCBT_KEYSKIPPED or HCBT_CLICKSKIPPED.
pub fn input_refused(ctx: &ApiContext, memory: &mut dyn GuestMemory, message: GuestMessage, remove: bool) -> bool {
    let code = if remove { HC_ACTION } else { HC_NOREMOVE };
    match input_hook_kind(message.message) {
        Some(WH_KEYBOARD) => {
            // wParam: the virtual key; lParam: the key message's.
            let vk = message.wparam & 0xFFFF;
            let refused = call_hooks(ctx, memory, WH_KEYBOARD, code, vk, u64::from(message.lparam)).is_some_and(|r| r != 0);
            if refused && hooked(ctx, memory, WH_CBT) {
                let _ = call_hooks(ctx, memory, WH_CBT, HCBT_KEYSKIPPED, vk, u64::from(message.lparam));
            }
            refused
        }
        Some(WH_MOUSE) => {
            let hook = user::scratch(ctx, 48);
            if hook == 0 {
                return false;
            }
            // (MOUSEHOOKSTRUCTEX in OTW's scratch memory, below 4 GiB.)
            write_mouse_hook(ctx, memory, hook, message);
            let refused = call_hooks(ctx, memory, WH_MOUSE, code, message.message, u64::from(hook)).is_some_and(|r| r != 0);
            if refused && hooked(ctx, memory, WH_CBT) {
                // Filled again: the hook may have changed it (Wine's).
                write_mouse_hook(ctx, memory, hook, message);
                let _ = call_hooks(ctx, memory, WH_CBT, HCBT_CLICKSKIPPED, message.message, u64::from(hook));
            }
            user::free_scratch(ctx, hook);
            refused
        }
        _ => false,
    }
}

/// The screen point of a mouse message from the input queue: a client
/// message's lParam is in its window's client coordinates, a non-client
/// one's and the wheel's on the screen.
pub fn message_point(gui: &GuiState, message: GuestMessage) -> (i32, i32) {
    let (x, y) = (message.lparam as u16 as i16 as i32, (message.lparam >> 16) as u16 as i16 as i32);
    let screen = matches!(message.message, WM_NCMOUSEFIRST..=WM_NCMOUSELAST | user::WM_MOUSEWHEEL | user::WM_MOUSEHWHEEL);
    if screen {
        return (x, y);
    }
    // (A mirrored window's client x runs from its right edge; the hooks'
    // points are the screen's, as on Windows: #822.)
    user::rtl::client_to_screen(gui, message.hwnd, x, y)
}

/// MOUSEHOOKSTRUCTEX for a mouse message: its point on the screen, its
/// window, its hit-test code (a non-client message's wParam, else
/// HTCLIENT) and, as Wine gives it, the message's wParam as mouseData
/// (the wheel's delta in its high word).
fn write_mouse_hook(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u32, message: GuestMessage) {
    let (x, y) = message_point(&ctx.shared.borrow().gui, message);
    let hit = if (WM_NCMOUSEFIRST..=WM_NCMOUSELAST).contains(&message.message) { message.wparam } else { HTCLIENT as u32 };
    let view = crate::win32::x64::View::new(memory, &MOUSEHOOKSTRUCTEX, va);
    for (index, value) in [x as u32, y as u32, message.hwnd, hit, 0, message.wparam].into_iter().enumerate() {
        view.set(memory, index, value);
    }
}

// ── WH_MSGFILTER and WH_SYSMSGFILTER ─────────────────────────────────────

/// Whether the thread has a message filter hook of either kind.
pub fn filtered(ctx: &ApiContext, memory: &dyn GuestMemory) -> bool {
    !ctx.shared.borrow().gui.hooks.is_empty() && (hooked(ctx, memory, WH_SYSMSGFILTER) || hooked(ctx, memory, WH_MSGFILTER))
}

/// CallMsgFilter(msg, code): WH_SYSMSGFILTER hooks, then (unless one took
/// it) WH_MSGFILTER ones, with the MSG at `msg`. Whether one took it
/// (answered nonzero): the loop then neither translates nor dispatches
/// it. `msg` whole: a 64-bit program's may be above 4 GiB (#2062).
pub fn call_msg_filter(ctx: &ApiContext, memory: &mut dyn GuestMemory, msg: u64, code: u32) -> bool {
    if !filtered(ctx, memory) {
        return false;
    }
    let taken = (hooked(ctx, memory, WH_SYSMSGFILTER) && call_hooks(ctx, memory, WH_SYSMSGFILTER, code, 0, msg).is_some_and(|r| r != 0))
        || (hooked(ctx, memory, WH_MSGFILTER) && call_hooks(ctx, memory, WH_MSGFILTER, code, 0, msg).is_some_and(|r| r != 0));
    if taken {
        // A key the hook took is never translated: its characters go.
        let message = user::read_message_at(memory, msg);
        if matches!(message.message, user::WM_KEYDOWN | user::WM_SYSKEYDOWN) {
            user::drop_key_chars(&mut ctx.shared.borrow_mut().gui, message.hwnd, message.lparam);
        }
    }
    taken
}

/// A message one of OTW's modal loops took (`code`: the loop's MSGF_*),
/// to the message filter hooks in a MSG: whether one took it.
pub fn filter_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32, message: GuestMessage) -> bool {
    if !filtered(ctx, memory) {
        return false;
    }
    let msg = user::scratch(ctx, 48);
    if msg == 0 {
        return false;
    }
    user::write_message(ctx, memory, msg, message);
    let taken = call_msg_filter(ctx, memory, u64::from(msg), code);
    user::free_scratch(ctx, msg);
    taken
}

/// The message a modal loop that has the mouse captured to `hwnd` (a
/// menu's owner, the window being moved, the one whose scroll bar is
/// pressed) would take for a raw input event: mouse messages to `hwnd` in
/// its client coordinates, keys as they come (to the same window). None
/// for a layout switch.
pub fn raw_message(gui: &GuiState, hwnd: u32, event: &RawInput) -> Option<GuestMessage> {
    let client = |x: i32, y: i32| {
        // (In a mirrored window's client coordinates too, #822.)
        let (cx, cy) = user::rtl::screen_to_client(gui, hwnd, x, y);
        user::make_long(cx, cy)
    };
    let flags = user::key_flags(gui);
    Some(match *event {
        RawInput::Move { x, y } => GuestMessage { hwnd, message: user::WM_MOUSEMOVE, wparam: flags, lparam: client(x, y) },
        RawInput::Button { x, y, button, down } => {
            // (The button's own bit as it is after the event: a release's
            // wParam has it clear, as on Windows, #1664, run 51338294033:
            // a scroll bar's WM_LBUTTONUP 0.)
            let bit = [0x01u32, 0x02, 0x10][button.min(2) as usize];
            let flags = if down { flags | bit } else { flags & !bit };
            let message = match (button, down) {
                (0, true) => 0x0201,
                (0, false) => 0x0202,
                (1, true) => 0x0204,
                (1, false) => 0x0205,
                (_, true) => 0x0207,
                (_, false) => 0x0208,
            };
            GuestMessage { hwnd, message, wparam: flags, lparam: client(x, y) }
        }
        RawInput::Key { vk, down, given, .. } => {
            // (A left or right Shift, Ctrl or Alt: the message's key has
            // no side, its lParam the side's scan code, #830; a key a
            // program typed: the scan code and flag it gave, #848.)
            let key = vk & 0xFF;
            let vk = crate::win32::keystate::generic(key);
            let alt = gui.keys[0x12] & 0x80 != 0;
            let message = match (down, alt || vk == 0x12 || vk == 0x79) {
                (true, false) => user::WM_KEYDOWN,
                (false, false) => user::WM_KEYUP,
                (true, true) => user::WM_SYSKEYDOWN,
                (false, true) => user::WM_SYSKEYUP,
            };
            let lparam = crate::win32::kbdapi::key_lparam_given(crate::win32::kbdlayout::current(), key, given)
                | match (down, vk) {
                    (true, _) => 0,
                    (false, 0) => 0x8000_0000,
                    (false, _) => 0xC000_0000,
                };
            GuestMessage { hwnd, message, wparam: vk, lparam }
        }
        RawInput::Wheel { x, y, delta, horizontal } => GuestMessage {
            hwnd,
            message: if horizontal { user::WM_MOUSEHWHEEL } else { user::WM_MOUSEWHEEL },
            wparam: (delta.clamp(-32768, 32767) as i16 as u16 as u32) << 16 | flags,
            lparam: user::make_long(x, y),
        },
        RawInput::Layout { .. } => return None,
    })
}

/// A raw input event a modal loop of OTW's took (it takes input before it
/// is a message), as the message Windows' loop would have had
/// (`raw_message`, which its PeekMessage takes from the input queue):
/// past the thread's WH_KEYBOARD or WH_MOUSE hooks, then its message
/// filter hooks with the loop's `code`. Whether a hook refused or took
/// it: the loop leaves it.
pub fn filter_raw(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32, hwnd: u32, event: &RawInput) -> bool {
    let thread = memory.current_thread();
    let message = {
        let shared = ctx.shared.borrow();
        let gui = &shared.gui;
        if gui.hooks.is_empty() {
            return false;
        }
        match raw_message(gui, hwnd, event) {
            Some(message) => (message, input_hooked(gui, thread, message.message)),
            None => return false,
        }
    };
    let (message, input) = message;
    if input && input_refused(ctx, memory, message, true) {
        return true;
    }
    filter_message(ctx, memory, code, message)
}

// ── HCBT_MOVESIZE ────────────────────────────────────────────────────────

/// Whether the thread's WH_CBT hooks refuse the end of a move or size loop
/// for `hwnd` with its new rectangle (a RECT, in its parent's coordinates;
/// the screen's for a top-level window), as Windows asks before
/// WM_EXITSIZEMOVE.
pub fn move_size_refused(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, rect: crate::win32::gfx::Rect) -> bool {
    if !hooked(ctx, memory, WH_CBT) {
        return false;
    }
    let at = user::scratch(ctx, 16);
    if at == 0 {
        return false;
    }
    let _ = crate::win32::gdi::write_rect(memory, at, rect);
    let refused = user::cbt_refuses(ctx, memory, HCBT_MOVESIZE, hwnd, at);
    user::free_scratch(ctx, at);
    refused
}

// ── SendInput, keybd_event, mouse_event ──────────────────────────────────

/// A KEYBDINPUT (or a keybd_event call) as the key event it makes, and
/// the scan code and extended flag a low-level hook gets with it
/// (`llhook::Info::key`), as Windows makes them (#840; measured on
/// Windows Server 2025, windows-oracle run 50322233212, `HOOKS.EXE
/// inject`, the same for a 32-bit and a 64-bit program):
///
/// - the hook's scanCode is wScan's low byte as the program gave it (0
///   stays 0: Windows does not look the key's own up), and LLKHF_EXTENDED
///   is KEYEVENTF_EXTENDEDKEY; the window's key and the keyboard's state
///   (GetAsyncKeyState) follow the virtual key;
/// - the window's key message has the same two in its lParam (the
///   event's `given`: `kbdapi::key_lparam_given`), and GetKeyState's
///   left or right key goes by the flag (`keystate::given_side`), #848;
/// - VK_CONTROL and VK_MENU are the left key's, with
///   KEYEVENTF_EXTENDEDKEY the right one's; VK_SHIFT is the left Shift
///   whatever the flag, the right one only by its scan code (0x36);
///   VK_LSHIFT ... VK_RMENU stay the side they name (VK_RCONTROL without
///   the flag is the right Ctrl, not extended for the hook; VK_LCONTROL
///   with it the left one, extended);
/// - the right Shift is LLKHF_EXTENDED for a hook whatever the flag;
/// - KEYEVENTF_SCANCODE: wVk is not looked at; the key is that of the
///   scan code's low seven bits in the layout, of the extended set with
///   KEYEVENTF_EXTENDEDKEY (0x1D: the right Ctrl); a scan code without a
///   key is 0xFF, an extended one without (0x36) 0; the keypad's keys
///   are the navigation keys' (Num Lock was off there);
/// - KEYEVENTF_UNICODE: VK_PACKET, the hook's scanCode the character;
/// - a virtual key of 0 is typed as it is (WM_KEYDOWN with wParam 0).
pub fn injected_key(gui: &GuiState, vk: u16, scan: u16, flags: u32) -> (RawInput, (u16, bool)) {
    let down = flags & 2 == 0; // KEYEVENTF_KEYUP
    let extended = flags & 1 != 0; // KEYEVENTF_EXTENDEDKEY
    if flags & 4 != 0 {
        // KEYEVENTF_UNICODE
        // (Its message has no scan code: the character is the hook's.)
        return (RawInput::Key { vk: 0xE7, down, ch: down.then_some(u32::from(scan)), origin: None, given: Some((0, extended)) }, (scan, extended));
    }
    let hkl = match gui.keyboard_layout {
        0 => crate::win32::kbdlayout::current(),
        hkl => hkl,
    };
    let (vk, scan) = if flags & 8 != 0 {
        // KEYEVENTF_SCANCODE
        let scan = scan & 0x7F;
        let code = u32::from(scan) | if extended { 0xE000 } else { 0 };
        let vk = match crate::win32::kbdapi::map_virtual_key(hkl, code, crate::win32::kbdapi::MAPVK_VSC_TO_VK_EX) {
            0 if !extended => 0xFF,
            vk => vk,
        };
        (vk, scan)
    } else {
        let vk = match vk {
            0x10 if scan & 0xFF == 0x36 => 0xA1,
            0x11 | 0x12 if extended => crate::win32::keystate::sided(u32::from(vk), true),
            vk => u32::from(vk),
        };
        (vk, scan & 0xFF)
    };
    // (No character: TranslateMessage makes it of the key state as of its
    // message, `user::input::CHARS_LATER`. Made of the keys routed by now,
    // the A of Ctrl, then A in one SendInput was an 'a', #2136.)
    (RawInput::Key { vk, down, ch: None, origin: None, given: Some((scan as u8, extended)) }, (scan, extended || vk == 0xA1))
}

/// One INPUT of SendInput (or a keybd_event, a mouse_event call) as the
/// raw input events it makes, in screen coordinates: the mouse's moves
/// (MOUSEEVENTF_ABSOLUTE: 0..65535 across the screen, else relative to
/// the cursor) before its buttons and wheel; a key with its character
/// (KEYEVENTF_UNICODE: the character alone, VK_PACKET; `injected_key`).
pub fn injected_events(gui: &GuiState, input: Injected) -> Vec<RawInput> {
    match input {
        Injected::Key { vk, scan, flags } => vec![injected_key(gui, vk, scan, flags).0],
        Injected::Mouse { dx, dy, data, flags } => {
            // (dx and dy are a move's alone: a button or the wheel
            // without MOUSEEVENTF_MOVE is where the cursor is, whatever
            // they hold. The MIRROR guest's drag presses with the
            // absolute point left in them and Windows presses under the
            // cursor: run 50468588074, #845.)
            let (x, y) = if flags & 1 == 0 {
                gui.cursor
            } else if flags & 0x8000 != 0 {
                let (w, h) = gui.screen;
                ((dx as i64 * i64::from(w.max(1)) / 65536) as i32, (dy as i64 * i64::from(h.max(1)) / 65536) as i32)
            } else {
                (gui.cursor.0 + dx, gui.cursor.1 + dy)
            };
            let mut events = Vec::new();
            if flags & 1 != 0 {
                events.push(RawInput::Move { x, y });
            }
            for (bit, button, down) in [(0x2, 0, true), (0x4, 0, false), (0x8, 1, true), (0x10, 1, false), (0x20, 2, true), (0x40, 2, false)] {
                if flags & bit != 0 {
                    events.push(RawInput::Button { x, y, button, down });
                }
            }
            for (bit, horizontal) in [(0x800, false), (0x1000, true)] {
                if flags & bit != 0 {
                    events.push(RawInput::Wheel { x, y, delta: data as i32, horizontal });
                }
            }
            events
        }
    }
}

/// A KEYBDINPUT or MOUSEINPUT.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Injected {
    Key { vk: u16, scan: u16, flags: u32 },
    Mouse { dx: i32, dy: i32, data: u32, flags: u32 },
}

/// The events `inputs` make (each with its time and dwExtraInfo), with
/// what the low-level hooks and a desktop are told of each: injected, and
/// for a relative mouse move how far it goes (a desktop moves its own
/// pointer by that, #831).
pub fn injected_inputs(gui: &GuiState, inputs: &[(Injected, u32, u64)]) -> Vec<(RawInput, crate::win32::llhook::Info)> {
    inputs
        .iter()
        .flat_map(|&(input, time, extra)| {
            let info = crate::win32::llhook::Info { injected: true, time, extra, ..Default::default() };
            let by = match input {
                // MOUSEEVENTF_MOVE without MOUSEEVENTF_ABSOLUTE.
                Injected::Mouse { dx, dy, flags, .. } if flags & 0x8001 == 1 => Some((dx, dy)),
                _ => None,
            };
            // (A key: with the scan code and extended flag the program
            // gave, which the hooks get, #840.)
            let key = match input {
                Injected::Key { vk, scan, flags } => Some(injected_key(gui, vk, scan, flags).1),
                Injected::Mouse { .. } => None,
            };
            injected_events(gui, input).into_iter().map(move |event| (event, crate::win32::llhook::Info { by: by.filter(|_| matches!(event, RawInput::Move { .. })), key, ..info }))
        })
        .collect()
}

/// Type the events a program made (SendInput, keybd_event, mouse_event)
/// as the keyboard's and the mouse's: the low-level hooks see them with
/// their INJECTED flags, time and dwExtraInfo first (#803). With a
/// desktop they go to it, which carries them out as the hardware's (the
/// shell's keys and clicks too, #831); else into this process's input.
pub fn inject(ctx: &ApiContext, inputs: &[(Injected, u32, u64)]) {
    // Their raw input first, made of the INPUTs as given (#1612).
    crate::win32::rawinput::injected(ctx, inputs);
    let events = injected_inputs(&ctx.shared.borrow().gui, inputs);
    if events.is_empty() {
        return;
    }
    if crate::win32::llhook::has_desktop() {
        crate::win32::llhook::inject(events.into_iter().map(|(event, info)| (event, crate::win32::llhook::told_ahead(&event, info))));
        return;
    }
    let mut shared = ctx.shared.borrow_mut();
    for (event, info) in events {
        crate::win32::llhook::hold_or_push(&mut shared.gui, event, info);
    }
    drop(shared);
    crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_MESSAGES);
}

/// SendInput(count, inputs, size): the number of INPUTs typed (0 for a
/// size that is not INPUT's, ERROR_INVALID_PARAMETER). The INPUTs at
/// their whole address (#2084).
pub fn send_input(ctx: &ApiContext, memory: &mut dyn GuestMemory, count: u32, at: u64, size: u32) -> u32 {
    let x64 = memory.ptr_size() == 8;
    let expected = if x64 { 40 } else { 28 };
    if size != expected || at == 0 {
        ctx.shared.borrow_mut().last_error = 87;
        return 0;
    }
    let base = if x64 { 8 } else { 4 };
    let mut inputs = Vec::new();
    for i in 0..count.min(4096) {
        let Some(bytes) = memory.read_bytes_at(at + u64::from(i * size), size as usize) else { break };
        let u32_at = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
        let u16_at = |o: usize| u16::from_le_bytes(bytes[o..o + 2].try_into().unwrap());
        let ptr_at = |o: usize| if x64 { u64::from_le_bytes(bytes[o..o + 8].try_into().unwrap()) } else { u64::from(u32_at(o)) };
        match u32_at(0) {
            // INPUT_MOUSE: dx, dy, mouseData, dwFlags, time, dwExtraInfo.
            0 => inputs.push((
                Injected::Mouse { dx: u32_at(base) as i32, dy: u32_at(base + 4) as i32, data: u32_at(base + 8), flags: u32_at(base + 12) },
                u32_at(base + 16),
                ptr_at(if x64 { base + 24 } else { base + 20 }),
            )),
            // INPUT_KEYBOARD: wVk, wScan, dwFlags, time, dwExtraInfo.
            1 => inputs.push((
                Injected::Key { vk: u16_at(base), scan: u16_at(base + 2), flags: u32_at(base + 4) },
                u32_at(base + 8),
                ptr_at(if x64 { base + 16 } else { base + 12 }),
            )),
            // INPUT_HARDWARE: nothing OTW types.
            _ => {}
        }
    }
    inject(ctx, &inputs);
    count
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::kernel::pe::ImportName;
    use crate::win32::GuestWindow;

    /// A thread whose hook procedures answer as set in `answers`, each
    /// call kept with its arguments and the 24 bytes its lParam points to
    /// then (the hook's structure).
    #[derive(Default)]
    struct Hooks {
        bytes: std::collections::BTreeMap<u32, u8>,
        answers: std::collections::BTreeMap<u32, u32>,
        /// An answer by the call (procedure, arguments, structure), before
        /// `answers`.
        answer: Option<Box<dyn Fn(u32, &[u32], &[u8]) -> Option<u32>>>,
        calls: Vec<(u32, Vec<u32>, Vec<u8>)>,
        thread: u32,
    }
    impl GuestMemory for Hooks {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.bytes.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            let structure = match args.get(2) {
                Some(&at) if at > 0x1000 => self.read_bytes(at, 24).unwrap_or_default(),
                _ => Vec::new(),
            };
            let answer = self.answer.as_ref().and_then(|answer| answer(func, args, &structure));
            self.calls.push((func, args.to_vec(), structure));
            Some(answer.unwrap_or_else(|| self.answers.get(&func).copied().unwrap_or(0)))
        }
        fn current_thread(&self) -> u32 {
            self.thread
        }
    }

    impl Hooks {
        fn calls_to(&self, func: u32) -> Vec<Vec<u32>> {
            self.calls.iter().filter(|c| c.0 == func).map(|c| c.1.clone()).collect()
        }
    }

    fn call(ctx: &ApiContext, memory: &mut Hooks, name: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).expect(name).value
    }

    fn set_hook(ctx: &ApiContext, memory: &mut Hooks, kind: i32, proc_va: u32, thread: u32) -> u32 {
        // (In a DLL, USER32's handle: Windows refuses a hook for every
        // thread without one, #825, or in the program's own EXE, #835.)
        call(ctx, memory, "SetWindowsHookExA", &[kind as u32, proc_va, 0xBFF6_0000, thread])
    }

    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    const KEYS: u32 = 0x5800_1000;
    const CBT: u32 = 0x5800_2000;
    const MOUSE: u32 = 0x5800_3000;
    const FILTER: u32 = 0x5800_4000;
    const SYSFILTER: u32 = 0x5800_5000;
    const MSG: u32 = 0x10_0000;

    fn with_window(thread: u32) -> ApiContext {
        let ctx = ApiContext::default();
        let window = GuestWindow { hwnd: 0x10, visible: true, x: 100, y: 100, width: 300, height: 200, thread, ..Default::default() };
        ctx.shared.borrow_mut().gui.windows.push(window);
        ctx
    }

    fn key(message: u32, vk: u32, lparam: u32) -> GuestMessage {
        GuestMessage { hwnd: 0x10, message, wparam: vk, lparam }
    }

    /// #801: a key message taken from the input queue goes past the
    /// thread's WH_KEYBOARD hooks first (HC_ACTION with PM_REMOVE,
    /// HC_NOREMOVE without; the virtual key and the message's lParam); a
    /// posted key message (PostMessage, not typed) does not.
    #[test]
    fn a_typed_key_goes_past_the_keyboard_hook_first() {
        let thread = 4120;
        let ctx = with_window(thread);
        let mut memory = Hooks { thread, ..Default::default() };
        set_hook(&ctx, &mut memory, WH_KEYBOARD, KEYS, thread);
        ctx.shared.borrow_mut().gui.queue.push_back(key(user::WM_KEYDOWN, 0x41, 0x001E_0001));
        assert_eq!(call(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0, 0, 0]), 1);
        assert_eq!(memory.calls_to(KEYS), vec![vec![HC_NOREMOVE, 0x41, 0x001E_0001]]);
        assert_eq!(call(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0, 0, 1]), 1);
        assert_eq!(memory.calls_to(KEYS)[1], vec![HC_ACTION, 0x41, 0x001E_0001]);
        assert_eq!(memory.read_u32(MSG + 4), Some(user::WM_KEYDOWN), "let through");
        assert!(ctx.shared.borrow().gui.queue.is_empty());

        // Posted: not input.
        ctx.shared.borrow_mut().gui.posted.push_back(key(user::WM_KEYDOWN, 0x42, 1));
        assert_eq!(call(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0, 0, 1]), 1);
        assert_eq!(memory.calls_to(KEYS).len(), 2);

        // Another thread's hook: not this thread's.
        let ctx = with_window(thread);
        let mut memory = Hooks { thread, ..Default::default() };
        set_hook(&ctx, &mut memory, WH_KEYBOARD, KEYS, thread + 4);
        ctx.shared.borrow_mut().gui.queue.push_back(key(user::WM_KEYUP, 0x41, 0xC01E_0001));
        assert_eq!(call(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0, 0, 1]), 1);
        assert!(memory.calls.is_empty());
    }

    /// #801: a WH_KEYBOARD hook answering nonzero drops the key (even
    /// with PM_NOREMOVE), and the thread's WH_CBT hooks get
    /// HCBT_KEYSKIPPED with the key; the next message comes instead, and
    /// the key's characters are not left for a later TranslateMessage.
    #[test]
    fn a_key_the_keyboard_hook_refuses_is_dropped_and_skipped() {
        let thread = 4120;
        for remove in [0, 1] {
            let ctx = with_window(thread);
            let mut memory = Hooks { thread, ..Default::default() };
            memory.answers.insert(KEYS, 1);
            set_hook(&ctx, &mut memory, WH_KEYBOARD, KEYS, 0);
            set_hook(&ctx, &mut memory, WH_CBT, CBT, thread);
            {
                let gui = &mut ctx.shared.borrow_mut().gui;
                gui.queue.push_back(key(user::WM_KEYDOWN, 0x41, 0x001E_0001));
                gui.pending_chars.push_back(GuestMessage { hwnd: 0x10, message: user::WM_CHAR, wparam: u32::from(b'a'), lparam: 0x001E_0001 }.into());
                gui.queue.push_back(GuestMessage { hwnd: 0x10, message: 0x0400, wparam: 0, lparam: 0 });
            }
            assert_eq!(call(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0, 0, remove]), 1);
            assert_eq!(memory.read_u32(MSG + 4), Some(0x0400), "the key skipped (PM_REMOVE {remove})");
            assert_eq!(memory.calls_to(CBT), vec![vec![HCBT_KEYSKIPPED, 0x41, 0x001E_0001]]);
            let gui = &ctx.shared.borrow().gui;
            assert_eq!(gui.queue.len(), 1 - remove as usize, "the key gone");
            assert!(gui.pending_chars.is_empty(), "its character too");
        }
    }

    /// #801: a mouse message taken from the input queue goes to the
    /// thread's WH_MOUSE hooks with its message number and a
    /// MOUSEHOOKSTRUCTEX: the point on the screen, the window, the hit
    /// test (a non-client message's own, else HTCLIENT) and mouseData;
    /// one refused is dropped with HCBT_CLICKSKIPPED.
    #[test]
    fn a_mouse_message_goes_past_the_mouse_hook() {
        let thread = 4120;
        let ctx = with_window(thread);
        let mut memory = Hooks { thread, ..Default::default() };
        set_hook(&ctx, &mut memory, WH_MOUSE, MOUSE, thread);
        set_hook(&ctx, &mut memory, WH_CBT, CBT, thread);
        let (cx, cy) = user::client_screen_origin(&ctx.shared.borrow().gui, 0x10);
        ctx.shared.borrow_mut().gui.queue.push_back(GuestMessage { hwnd: 0x10, message: 0x0201, wparam: 1, lparam: user::make_long(5, 7) });
        assert_eq!(call(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0, 0, 1]), 1);
        let (func, args, hook) = memory.calls[0].clone();
        assert_eq!((func, args[0], args[1]), (MOUSE, HC_ACTION, 0x0201));
        let fields: Vec<u32> = (0..6).map(|i| u32_at(&hook, i * 4)).collect();
        assert_eq!(fields, vec![(cx + 5) as u32, (cy + 7) as u32, 0x10, HTCLIENT as u32, 0, 1]);

        // Non-client: the hit test is its own, the point the screen's.
        memory.answers.insert(MOUSE, 1);
        ctx.shared.borrow_mut().gui.queue.push_back(GuestMessage { hwnd: 0x10, message: 0x00A1, wparam: 2, lparam: user::make_long(150, 105) });
        assert_eq!(call(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0, 0, 1]), 0, "refused: nothing left");
        let skipped: Vec<_> = memory.calls.iter().filter(|c| c.0 == CBT).collect();
        assert_eq!(skipped.len(), 1);
        assert_eq!((skipped[0].1[0], skipped[0].1[1]), (HCBT_CLICKSKIPPED, 0x00A1));
        let fields: Vec<u32> = (0..4).map(|i| u32_at(&skipped[0].2, i * 4)).collect();
        assert_eq!(fields, vec![150, 105, 0x10, 2]);
        assert!(ctx.shared.borrow().gui.queue.is_empty());
    }

    /// The input path's cost with no hook: nothing is called, nothing
    /// allocated.
    #[test]
    fn without_hooks_input_goes_through_untouched() {
        let _desktop = crate::win32::llhook::TestDesktop::new();
        let ctx = with_window(1);
        let gui = &ctx.shared.borrow().gui;
        assert!(!input_hooked(gui, 1, user::WM_KEYDOWN));
        assert!(!crate::win32::llhook::any());
        assert_eq!(input_hook_kind(user::WM_CHAR), None, "characters are posted, not input");
        assert_eq!(input_hook_kind(user::WM_MOUSEWHEEL), Some(WH_MOUSE));
        assert_eq!(input_hook_kind(0x00A9), Some(WH_MOUSE), "WM_NCMBUTTONDBLCLK");
    }

    /// #802: CallMsgFilter asks WH_SYSMSGFILTER hooks first and stops at
    /// one that took the message; else WH_MSGFILTER ones (Wine's
    /// NtUserCallMsgFilter). CallMsgFilterW is the same.
    #[test]
    fn call_msg_filter_asks_the_system_hooks_first() {
        let thread = 4120;
        let ctx = with_window(thread);
        let mut memory = Hooks { thread, ..Default::default() };
        assert_eq!(call(&ctx, &mut memory, "CallMsgFilterA", &[MSG, 0x4000]), 0, "no hooks");
        set_hook(&ctx, &mut memory, WH_MSGFILTER, FILTER, thread);
        set_hook(&ctx, &mut memory, WH_SYSMSGFILTER, SYSFILTER, 0);
        assert_eq!(call(&ctx, &mut memory, "CallMsgFilterA", &[MSG, 0x4000]), 0);
        assert_eq!(memory.calls.iter().map(|c| (c.0, c.1.clone())).collect::<Vec<_>>(), vec![(SYSFILTER, vec![0x4000, 0, MSG]), (FILTER, vec![0x4000, 0, MSG])]);
        memory.answers.insert(FILTER, 1);
        assert_eq!(call(&ctx, &mut memory, "CallMsgFilterW", &[MSG, 0x4001]), 1);
        memory.answers.insert(SYSFILTER, 1);
        memory.calls.clear();
        assert_eq!(call(&ctx, &mut memory, "CallMsgFilterA", &[MSG, 0x4002]), 1);
        assert_eq!(memory.calls.len(), 1, "the system's took it");
    }

    /// #802: IsDialogMessage gives the message to the thread's
    /// WH_MSGFILTER hooks first (MSGF_DIALOGBOX, the program's own MSG);
    /// one that took it makes it TRUE without the dialog's handling.
    #[test]
    fn is_dialog_message_asks_the_message_filter_first() {
        let thread = 4120;
        let ctx = with_window(thread);
        let mut memory = Hooks { thread, ..Default::default() };
        set_hook(&ctx, &mut memory, WH_MSGFILTER, FILTER, thread);
        user::write_message(&ctx, &mut memory, MSG, GuestMessage { hwnd: 0x99, message: 0x0400, wparam: 0, lparam: 0 });
        assert_eq!(call(&ctx, &mut memory, "IsDialogMessageA", &[0x10, MSG]), 0, "not the dialog's");
        assert_eq!(memory.calls_to(FILTER), vec![vec![MSGF_DIALOGBOX, 0, MSG]]);
        memory.answers.insert(FILTER, 1);
        assert_eq!(call(&ctx, &mut memory, "IsDialogMessageA", &[0x10, MSG]), 1, "the hook took it");
        assert_eq!(call(&ctx, &mut memory, "IsDialogMessageA", &[0x77, MSG]), 0, "no such dialog: not asked");
        assert_eq!(memory.calls_to(FILTER).len(), 2);
    }

    /// #802: a modal loop's raw input as the message Windows' loop would
    /// have had: the mouse to the captured window in its client
    /// coordinates, keys with their lParam; the filter sees it in a MSG
    /// with the loop's code.
    #[test]
    fn a_modal_loops_input_goes_to_the_message_filter_as_a_message() {
        let thread = 4120;
        let ctx = with_window(thread);
        let mut memory = Hooks { thread, ..Default::default() };
        let (cx, cy) = user::client_screen_origin(&ctx.shared.borrow().gui, 0x10);
        let shared = ctx.shared.borrow();
        let gui = &shared.gui;
        assert_eq!(
            raw_message(gui, 0x10, &RawInput::Move { x: cx + 3, y: cy + 4 }),
            Some(GuestMessage { hwnd: 0x10, message: user::WM_MOUSEMOVE, wparam: 0, lparam: user::make_long(3, 4) })
        );
        assert_eq!(raw_message(gui, 0x10, &RawInput::Button { x: cx, y: cy, button: 0, down: false }).map(|m| m.message), Some(0x0202));
        let esc = raw_message(gui, 0x10, &RawInput::Key { vk: 0x1B, down: true, ch: None, origin: None, given: None }).unwrap();
        assert_eq!((esc.message, esc.wparam, esc.lparam & 0xC000_FFFF), (user::WM_KEYDOWN, 0x1B, 1));
        assert_eq!(raw_message(gui, 0x10, &RawInput::Layout { hkl: 0x0409_0409, flags: 0, from: 0 }), None);
        drop(shared);

        assert!(!filter_raw(&ctx, &mut memory, MSGF_MENU, 0x10, &RawInput::Move { x: 0, y: 0 }), "no hook: nothing asked");
        assert!(memory.calls.is_empty());
        set_hook(&ctx, &mut memory, WH_MSGFILTER, FILTER, thread);
        memory.answers.insert(FILTER, 1);
        assert!(filter_raw(&ctx, &mut memory, MSGF_SCROLLBAR, 0x10, &RawInput::Move { x: cx + 3, y: cy + 4 }));
        let (_, args, msg) = memory.calls[0].clone();
        assert_eq!(args[0], MSGF_SCROLLBAR);
        assert_eq!((u32_at(&msg, 0), u32_at(&msg, 4), u32_at(&msg, 12)), (0x10, user::WM_MOUSEMOVE, user::make_long(3, 4)));
    }

    /// #801: the end of a move/size loop asks the WH_CBT hooks
    /// (HCBT_MOVESIZE, the window, its new RECT); nonzero refuses it.
    #[test]
    fn the_end_of_a_move_asks_hcbt_movesize() {
        let thread = 4120;
        let ctx = with_window(thread);
        let mut memory = Hooks { thread, ..Default::default() };
        let rect = crate::win32::gfx::Rect::new(10, 20, 310, 220);
        assert!(!move_size_refused(&ctx, &mut memory, 0x10, rect), "no hook");
        set_hook(&ctx, &mut memory, WH_CBT, CBT, thread);
        assert!(!move_size_refused(&ctx, &mut memory, 0x10, rect));
        let (_, args, structure) = memory.calls[0].clone();
        assert_eq!((args[0], args[1]), (HCBT_MOVESIZE, 0x10));
        assert_eq!((0..4).map(|i| u32_at(&structure, i * 4)).collect::<Vec<_>>(), vec![10, 20, 310, 220]);
        memory.answers.insert(CBT, 1);
        assert!(move_size_refused(&ctx, &mut memory, 0x10, rect));
    }

    /// #801, #803: raw input goes past the low-level hooks before it is
    /// a message (WH_KEYBOARD_LL: the key's message and a
    /// KBDLLHOOKSTRUCT; WH_MOUSE_LL: the mouse's and an MSLLHOOKSTRUCT);
    /// a nonzero answer drops the event before it is a message.
    #[test]
    fn raw_input_goes_past_the_low_level_hooks() {
        let _desktop = crate::win32::llhook::TestDesktop::new();
        let thread = 4120;
        let ctx = with_window(thread);
        ctx.shared.borrow_mut().gui.focus_hwnd = 0x10;
        let mut memory = Hooks { thread, ..Default::default() };
        set_hook(&ctx, &mut memory, WH_KEYBOARD_LL, KEYS, 0);
        set_hook(&ctx, &mut memory, WH_MOUSE_LL, MOUSE, 0);
        let hold = |event: RawInput| crate::win32::llhook::hold_or_push(&mut ctx.shared.borrow_mut().gui, event, Default::default());
        hold(RawInput::Key { vk: 0x41, down: false, ch: None, origin: None, given: None });
        hold(RawInput::Wheel { x: 50, y: 60, delta: -120, horizontal: false });
        assert!(ctx.shared.borrow().gui.input.is_empty(), "held for the hooks");
        // Asked one at a time, as the thread takes its input.
        call(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0, 0, 1]);
        assert_eq!(memory.calls.len(), 1);
        while call(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0, 0, 1]) != 0 {}
        let (func, args, structure) = memory.calls[0].clone();
        assert_eq!((func, args[0], args[1]), (KEYS, HC_ACTION, user::WM_KEYUP));
        assert_eq!((u32_at(&structure, 0), u32_at(&structure, 8) & 0x80), (0x41, 0x80), "vkCode, LLKHF_UP");
        let (func, args, structure) = memory.calls[1].clone();
        assert_eq!((func, args[1]), (MOUSE, user::WM_MOUSEWHEEL));
        assert_eq!((0..3).map(|i| u32_at(&structure, i * 4)).collect::<Vec<_>>(), vec![50, 60, 0xFF88_0000]);

        // Refused: PeekMessage finds nothing, and the key never was.
        memory.answers.insert(KEYS, 1);
        hold(RawInput::Key { vk: 0x41, down: true, ch: Some(u32::from(b'a')), origin: None, given: None });
        assert_eq!(call(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0, 0, 1]), 0);
        assert!(ctx.shared.borrow().gui.queue.is_empty() && ctx.shared.borrow().gui.pending_chars.is_empty());
        assert!(ctx.shared.borrow().gui.held.is_empty());
    }

    /// #803: a low-level hook set by another thread of the program is
    /// called on that thread, as its message loop runs: the input waits
    /// for it, the window's thread finds nothing meanwhile.
    #[test]
    fn a_low_level_hook_is_called_on_the_thread_that_set_it() {
        let _desktop = crate::win32::llhook::TestDesktop::new();
        let thread = 4120;
        let hooker = 4124;
        let ctx = with_window(thread);
        ctx.shared.borrow_mut().gui.focus_hwnd = 0x10;
        let mut memory = Hooks { thread, ..Default::default() };
        let mut other = Hooks { thread: hooker, ..Default::default() };
        set_hook(&ctx, &mut other, WH_KEYBOARD_LL, KEYS, 0);
        crate::win32::llhook::hold_or_push(&mut ctx.shared.borrow_mut().gui, RawInput::Key { vk: 0x52, down: true, ch: Some(u32::from(b'r')), origin: None, given: None }, Default::default());
        assert_eq!(call(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0, 0, 1]), 0, "held");
        assert!(memory.calls.is_empty(), "not called on the window's thread");
        // The hook's thread looks for messages: its hook runs there.
        call(&ctx, &mut other, "PeekMessageA", &[MSG, 0, 0, 0, 1]);
        assert_eq!(other.calls_to(KEYS), vec![vec![HC_ACTION, user::WM_KEYDOWN, other.calls[0].1[2]]]);
        assert_eq!(call(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0, 0, 1]), 1, "let go");
        assert_eq!(user::read_message(&mut memory, MSG).message, user::WM_KEYDOWN);
    }

    /// #803: SendInput's and keybd_event's keys come to the low-level
    /// hooks LLKHF_INJECTED with their dwExtraInfo (INPUT in the 32-bit
    /// layout, 28 bytes), then to the window.
    #[test]
    fn sendinput_keys_reach_the_hooks_injected() {
        let _desktop = crate::win32::llhook::TestDesktop::new();
        let thread = 4120;
        let ctx = with_window(thread);
        ctx.shared.borrow_mut().gui.focus_hwnd = 0x10;
        let mut memory = Hooks { thread, ..Default::default() };
        set_hook(&ctx, &mut memory, WH_KEYBOARD_LL, KEYS, 0);
        const INPUTS: u32 = 0x20_0000;
        let mut input = vec![0u8; 56];
        for (i, flags) in [(0usize, 0u32), (28, 2)] {
            input[i] = 1; // INPUT_KEYBOARD
            input[i + 4] = 0x4A; // wVk
            input[i + 8..i + 12].copy_from_slice(&flags.to_le_bytes());
            input[i + 16..i + 20].copy_from_slice(&0x5A5Au32.to_le_bytes());
        }
        memory.write_bytes(INPUTS, &input);
        assert_eq!(call(&ctx, &mut memory, "SendInput", &[2, INPUTS, 28]), 2);
        assert_eq!(call(&ctx, &mut memory, "SendInput", &[1, INPUTS, 40]), 0, "not INPUT's size");
        call(&ctx, &mut memory, "keybd_event", &[0x4B, 0, 0, 0x77]);
        let mut keys = Vec::new();
        while call(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0, 0, 1]) != 0 {
            let message = user::read_message(&mut memory, MSG);
            if message.message == user::WM_KEYDOWN {
                keys.push(message.wparam);
            }
        }
        assert_eq!(keys, vec![0x4A, 0x4B]);
        let seen: Vec<(u32, u32, u32)> =
            memory.calls.iter().filter(|c| c.0 == KEYS).map(|c| (u32_at(&c.2, 0), u32_at(&c.2, 8), u32_at(&c.2, 16))).collect();
        assert_eq!(seen, vec![(0x4A, 0x10, 0x5A5A), (0x4A, 0x90, 0x5A5A), (0x4B, 0x10, 0x77)]);
    }

    /// mouse_event's and SendInput's mouse: relative moves from the
    /// cursor, absolute ones in 0..65535 across the screen, then buttons
    /// and the wheel at that point.
    #[test]
    fn injected_mouse_input_is_placed_as_windows_does() {
        let mut gui = GuiState::default();
        gui.screen = (800, 600);
        gui.cursor = (10, 20);
        let relative = injected_events(&gui, Injected::Mouse { dx: 5, dy: -5, data: 0, flags: 0x1 | 0x8 });
        assert_eq!(relative, vec![RawInput::Move { x: 15, y: 15 }, RawInput::Button { x: 15, y: 15, button: 1, down: true }]);
        let absolute = injected_events(&gui, Injected::Mouse { dx: 32768, dy: 32768, data: (-120i32) as u32, flags: 0x8001 | 0x800 });
        assert_eq!(absolute, vec![RawInput::Move { x: 400, y: 300 }, RawInput::Wheel { x: 400, y: 300, delta: -120, horizontal: false }]);
        let unicode = injected_events(&gui, Injected::Key { vk: 0, scan: 0x17C, flags: 4 });
        assert_eq!(unicode, vec![RawInput::Key { vk: 0xE7, down: true, ch: Some(0x17C), origin: None, given: Some((0, false)) }]);
        // A button alone is under the cursor, whatever dx and dy hold
        // (the MIRROR guest's drag leaves the absolute point in them;
        // Windows pressed on the header's divider, run 50468588074).
        let press = injected_events(&gui, Injected::Mouse { dx: 30000, dy: 20000, data: 0, flags: 0x2 });
        assert_eq!(press, vec![RawInput::Button { x: 10, y: 20, button: 0, down: true }]);
        let wheel = injected_events(&gui, Injected::Mouse { dx: 30000, dy: 20000, data: 120, flags: 0x8800 });
        assert_eq!(wheel, vec![RawInput::Wheel { x: 10, y: 20, delta: 120, horizontal: false }]);
        // #831: what the hooks and a desktop are told: injected, the time
        // and dwExtraInfo, and how far a relative move goes (the move
        // alone, not the click with it; not a move to a point).
        let told = injected_inputs(&gui, &[(Injected::Mouse { dx: 5, dy: -5, data: 0, flags: 0x1 | 0x8 }, 7, 0x99), (Injected::Mouse { dx: 32768, dy: 32768, data: 0, flags: 0x8001 }, 0, 0)]);
        let info = crate::win32::llhook::Info { injected: true, time: 7, extra: 0x99, ..Default::default() };
        assert_eq!(
            told,
            vec![
                (RawInput::Move { x: 15, y: 15 }, crate::win32::llhook::Info { by: Some((5, -5)), ..info }),
                (RawInput::Button { x: 15, y: 15, button: 1, down: true }, info),
                (RawInput::Move { x: 400, y: 300 }, crate::win32::llhook::Info { injected: true, ..Default::default() }),
            ]
        );
        // #830, #840: KEYEVENTF_EXTENDEDKEY makes VK_CONTROL and VK_MENU
        // the right key's (not VK_SHIFT: Windows keeps it the left one);
        // a side named stays.
        let vks = |vk: u16, flags: u32| match injected_events(&gui, Injected::Key { vk, scan: 0, flags })[..] {
            [RawInput::Key { vk, down, .. }] => (vk, down),
            _ => panic!("one key"),
        };
        assert_eq!((vks(0x11, 1), vks(0x12, 1 | 2), vks(0x10, 1)), ((0xA3, true), (0xA5, false), (0x10, true)));
        assert_eq!((vks(0x11, 0), vks(0xA2, 1), vks(0xA5, 0), vks(0x41, 1)), ((0x11, true), (0xA2, true), (0xA5, true), (0x41, true)));
    }

    /// #840: what a low-level keyboard hook gets for each key SendInput
    /// types, as Windows Server 2025 gave it to `HOOKS.EXE inject`
    /// (windows-oracle run 50322233212; its "inj-case N VK SCAN FLAGS" and
    /// the "inj-ll MSG VK SCAN FLAGS" of the key going down and up, the
    /// same for the 32-bit and the 64-bit program). Each key is typed down
    /// and up through `injected_inputs` and `llhook::describe`, one
    /// keyboard for all of them, as there.
    #[test]
    fn a_hook_gets_sendinputs_scan_code_and_extended_flag_as_windows_gives_them() {
        let _desktop = crate::win32::llhook::TestDesktop::new();
        let gui = GuiState::default();
        // (wVk, wScan, dwFlags) and the hook's (message, vkCode,
        // scanCode, flags) for the press; the release is the same with
        // LLKHF_UP and without LLKHF_ALTDOWN, WM_KEYUP (the Alt's too).
        const E: u32 = 1; // KEYEVENTF_EXTENDEDKEY
        const S: u32 = 8; // KEYEVENTF_SCANCODE
        #[rustfmt::skip]
        let windows: &[((u16, u16, u32), (u32, u32, u32, u32))] = &[
            // Shift, Ctrl and Alt without a scan code: the key without a
            // side, the left one, the right one; each plain and with
            // KEYEVENTF_EXTENDEDKEY.
            ((0x10, 0, 0), (0x100, 0xA0, 0, 0x10)), ((0x10, 0, E), (0x100, 0xA0, 0, 0x11)),
            ((0xA0, 0, 0), (0x100, 0xA0, 0, 0x10)), ((0xA0, 0, E), (0x100, 0xA0, 0, 0x11)),
            ((0xA1, 0, 0), (0x100, 0xA1, 0, 0x11)), ((0xA1, 0, E), (0x100, 0xA1, 0, 0x11)),
            ((0x11, 0, 0), (0x100, 0xA2, 0, 0x10)), ((0x11, 0, E), (0x100, 0xA3, 0, 0x11)),
            ((0xA2, 0, 0), (0x100, 0xA2, 0, 0x10)), ((0xA2, 0, E), (0x100, 0xA2, 0, 0x11)),
            ((0xA3, 0, 0), (0x100, 0xA3, 0, 0x10)), ((0xA3, 0, E), (0x100, 0xA3, 0, 0x11)),
            ((0x12, 0, 0), (0x104, 0xA4, 0, 0x30)), ((0x12, 0, E), (0x104, 0xA5, 0, 0x31)),
            ((0xA4, 0, 0), (0x104, 0xA4, 0, 0x30)), ((0xA4, 0, E), (0x104, 0xA4, 0, 0x31)),
            ((0xA5, 0, 0), (0x104, 0xA5, 0, 0x30)), ((0xA5, 0, E), (0x104, 0xA5, 0, 0x31)),
            // With a scan code: VK_SHIFT is the right Shift by 0x36 (a
            // side named is not changed by it).
            ((0x10, 0x2A, 0), (0x100, 0xA0, 0x2A, 0x10)), ((0x10, 0x36, 0), (0x100, 0xA1, 0x36, 0x11)),
            ((0xA1, 0x36, 0), (0x100, 0xA1, 0x36, 0x11)), ((0xA0, 0x36, 0), (0x100, 0xA0, 0x36, 0x10)),
            ((0x11, 0x1D, 0), (0x100, 0xA2, 0x1D, 0x10)), ((0x11, 0x1D, E), (0x100, 0xA3, 0x1D, 0x11)),
            ((0x12, 0x38, E), (0x104, 0xA5, 0x38, 0x31)),
            // Other keys: the scan code as given (none, another key's,
            // its low byte), the flag as given.
            ((0x41, 0, 0), (0x100, 0x41, 0, 0x10)), ((0x41, 0x1E, 0), (0x100, 0x41, 0x1E, 0x10)),
            ((0x41, 0x55, 0), (0x100, 0x41, 0x55, 0x10)), ((0x41, 0x1234, 0), (0x100, 0x41, 0x34, 0x10)),
            ((0x41, 0x9E, 0), (0x100, 0x41, 0x9E, 0x10)), ((0x41, 0, E), (0x100, 0x41, 0, 0x11)),
            ((0x41, 0x1E, E), (0x100, 0x41, 0x1E, 0x11)), ((0x0D, 0, 0), (0x100, 0x0D, 0, 0x10)),
            ((0x0D, 0x1C, E), (0x100, 0x0D, 0x1C, 0x11)), ((0x25, 0, 0), (0x100, 0x25, 0, 0x10)),
            ((0x25, 0, E), (0x100, 0x25, 0, 0x11)), ((0x25, 0x4B, E), (0x100, 0x25, 0x4B, 0x11)),
            ((0x2D, 0, 0), (0x100, 0x2D, 0, 0x10)), ((0x64, 0, 0), (0x100, 0x64, 0, 0x10)),
            ((0x09, 0, 0), (0x100, 0x09, 0, 0x10)),
            // KEYEVENTF_SCANCODE: the scan code's key, wVk not looked at.
            ((0, 0x1E, S), (0x100, 0x41, 0x1E, 0x10)), ((0x42, 0x1E, S), (0x100, 0x41, 0x1E, 0x10)),
            ((0, 0x2A, S), (0x100, 0xA0, 0x2A, 0x10)), ((0, 0x36, S), (0x100, 0xA1, 0x36, 0x11)),
            ((0, 0x36, S | E), (0x100, 0, 0x36, 0x11)),
            ((0, 0x1D, S), (0x100, 0xA2, 0x1D, 0x10)), ((0, 0x1D, S | E), (0x100, 0xA3, 0x1D, 0x11)),
            ((0, 0xE01D, S), (0x100, 0xA2, 0x1D, 0x10)),
            ((0, 0x38, S), (0x104, 0xA4, 0x38, 0x30)), ((0, 0x38, S | E), (0x104, 0xA5, 0x38, 0x31)),
            ((0, 0x1C, S), (0x100, 0x0D, 0x1C, 0x10)), ((0, 0x1C, S | E), (0x100, 0x0D, 0x1C, 0x11)),
            ((0, 0x4B, S), (0x100, 0x25, 0x4B, 0x10)), ((0, 0x4B, S | E), (0x100, 0x25, 0x4B, 0x11)),
            ((0, 0x52, S), (0x100, 0x2D, 0x52, 0x10)), ((0, 0x52, S | E), (0x100, 0x2D, 0x52, 0x11)),
            ((0, 0x9E, S), (0x100, 0x41, 0x1E, 0x10)), ((0, 0x7F, S), (0x100, 0xFF, 0x7F, 0x10)),
            ((0, 0, S), (0x100, 0xFF, 0, 0x10)),
            // KEYEVENTF_UNICODE: VK_PACKET, the character as the scan code.
            ((0, 0x17C, 4), (0x100, 0xE7, 0x17C, 0x10)),
            // No key at all.
            ((0, 0, 0), (0x100, 0, 0, 0x10)),
        ];
        for &((vk, scan, flags), press) in windows {
            let mut seen = Vec::new();
            for flags in [flags, flags | 2] {
                let typed = injected_inputs(&gui, &[(Injected::Key { vk, scan, flags }, 0, 0)]);
                assert_eq!(typed.len(), 1, "{vk:#x} {scan:#x} {flags:#x}");
                let (event, info) = typed[0];
                assert!(info.injected);
                seen.push(crate::win32::llhook::describe_for_tests(&event, info));
            }
            let release = (0x101, press.1, press.2, press.3 & !0x20 | 0x80);
            assert_eq!(seen, vec![press, release], "SendInput of vk {vk:#x} scan {scan:#x} flags {flags:#x}");
        }
        // The keyboard's state follows the hook's key (GetAsyncKeyState
        // there: the left Shift for VK_SHIFT with the flag, the right
        // Ctrl for VK_RCONTROL without it).
        let key = |vk: u16, scan: u16, flags: u32| match injected_key(&gui, vk, scan, flags).0 {
            RawInput::Key { vk, .. } => crate::win32::keystate::sided(vk, false),
            _ => unreachable!(),
        };
        assert_eq!((key(0x10, 0, E), key(0xA3, 0, 0), key(0xA2, 0, E), key(0x10, 0x36, 0)), (0xA0, 0xA3, 0xA2, 0xA1));
    }

    /// #848: the window's key message for a key SendInput typed has the
    /// scan code and KEYEVENTF_EXTENDEDKEY the program gave in its
    /// lParam, as measured on Windows Server 2025 (windows-oracle run
    /// 50322233212, `HOOKS.EXE inject`: its "inj-wnd MSG WPARAM LPARAM"
    /// of each key going down and up): wScan's low byte in bits 16-23
    /// (0 when none was given, not the key's own), the flag in bit 24
    /// but for Shift; Alt's own messages with the context bit going
    /// down only; virtual key 0 let go without the previous-state bit.
    #[test]
    fn a_window_gets_sendinputs_scan_code_and_extended_flag_in_the_lparam() {
        let _desktop = crate::win32::llhook::TestDesktop::new();
        let thread = 4120;
        let ctx = with_window(thread);
        ctx.shared.borrow_mut().gui.focus_hwnd = 0x10;
        let pid = ctx.shared.borrow().pid;
        crate::win32::foreground::set_by_user(pid, 0x10);
        let mut memory = Hooks { thread, ..Default::default() };
        // (wVk, wScan, dwFlags), the press's (message, wParam, lParam),
        // the release's (message, lParam).
        #[rustfmt::skip]
        let windows: &[((u16, u16, u32), (u32, u32, u32), (u32, u32))] = &[
            ((0x10, 0x0, 0x0), (0x100, 0x10, 0x1), (0x101, 0xc0000001)), ((0x10, 0x0, 0x1), (0x100, 0x10, 0x1), (0x101, 0xc0000001)),
            ((0xa0, 0x0, 0x0), (0x100, 0x10, 0x1), (0x101, 0xc0000001)), ((0xa0, 0x0, 0x1), (0x100, 0x10, 0x1), (0x101, 0xc0000001)),
            ((0xa1, 0x0, 0x0), (0x100, 0x10, 0x1), (0x101, 0xc0000001)), ((0xa1, 0x0, 0x1), (0x100, 0x10, 0x1), (0x101, 0xc0000001)),
            ((0x11, 0x0, 0x0), (0x100, 0x11, 0x1), (0x101, 0xc0000001)), ((0x11, 0x0, 0x1), (0x100, 0x11, 0x1000001), (0x101, 0xc1000001)),
            ((0xa2, 0x0, 0x0), (0x100, 0x11, 0x1), (0x101, 0xc0000001)), ((0xa2, 0x0, 0x1), (0x100, 0x11, 0x1000001), (0x101, 0xc1000001)),
            ((0xa3, 0x0, 0x0), (0x100, 0x11, 0x1), (0x101, 0xc0000001)), ((0xa3, 0x0, 0x1), (0x100, 0x11, 0x1000001), (0x101, 0xc1000001)),
            ((0x12, 0x0, 0x0), (0x104, 0x12, 0x20000001), (0x105, 0xc0000001)), ((0x12, 0x0, 0x1), (0x104, 0x12, 0x21000001), (0x105, 0xc1000001)),
            ((0xa4, 0x0, 0x0), (0x104, 0x12, 0x20000001), (0x105, 0xc0000001)), ((0xa4, 0x0, 0x1), (0x104, 0x12, 0x21000001), (0x105, 0xc1000001)),
            ((0xa5, 0x0, 0x0), (0x104, 0x12, 0x20000001), (0x105, 0xc0000001)), ((0xa5, 0x0, 0x1), (0x104, 0x12, 0x21000001), (0x105, 0xc1000001)),
            ((0x10, 0x2a, 0x0), (0x100, 0x10, 0x2a0001), (0x101, 0xc02a0001)), ((0x10, 0x36, 0x0), (0x100, 0x10, 0x360001), (0x101, 0xc0360001)),
            ((0xa1, 0x36, 0x0), (0x100, 0x10, 0x360001), (0x101, 0xc0360001)), ((0xa0, 0x36, 0x0), (0x100, 0x10, 0x360001), (0x101, 0xc0360001)),
            ((0x11, 0x1d, 0x0), (0x100, 0x11, 0x1d0001), (0x101, 0xc01d0001)), ((0x11, 0x1d, 0x1), (0x100, 0x11, 0x11d0001), (0x101, 0xc11d0001)),
            ((0x12, 0x38, 0x1), (0x104, 0x12, 0x21380001), (0x105, 0xc1380001)), ((0x41, 0x0, 0x0), (0x100, 0x41, 0x1), (0x101, 0xc0000001)),
            ((0x41, 0x1e, 0x0), (0x100, 0x41, 0x1e0001), (0x101, 0xc01e0001)), ((0x41, 0x55, 0x0), (0x100, 0x41, 0x550001), (0x101, 0xc0550001)),
            ((0x41, 0x1234, 0x0), (0x100, 0x41, 0x340001), (0x101, 0xc0340001)), ((0x41, 0x9e, 0x0), (0x100, 0x41, 0x9e0001), (0x101, 0xc09e0001)),
            ((0x41, 0x0, 0x1), (0x100, 0x41, 0x1000001), (0x101, 0xc1000001)), ((0x41, 0x1e, 0x1), (0x100, 0x41, 0x11e0001), (0x101, 0xc11e0001)),
            ((0xd, 0x0, 0x0), (0x100, 0xd, 0x1), (0x101, 0xc0000001)), ((0xd, 0x1c, 0x1), (0x100, 0xd, 0x11c0001), (0x101, 0xc11c0001)),
            ((0x25, 0x0, 0x0), (0x100, 0x25, 0x1), (0x101, 0xc0000001)), ((0x25, 0x0, 0x1), (0x100, 0x25, 0x1000001), (0x101, 0xc1000001)),
            ((0x25, 0x4b, 0x1), (0x100, 0x25, 0x14b0001), (0x101, 0xc14b0001)), ((0x2d, 0x0, 0x0), (0x100, 0x2d, 0x1), (0x101, 0xc0000001)),
            ((0x64, 0x0, 0x0), (0x100, 0x64, 0x1), (0x101, 0xc0000001)), ((0x9, 0x0, 0x0), (0x100, 0x9, 0x1), (0x101, 0xc0000001)),
            ((0x0, 0x1e, 0x8), (0x100, 0x41, 0x1e0001), (0x101, 0xc01e0001)), ((0x42, 0x1e, 0x8), (0x100, 0x41, 0x1e0001), (0x101, 0xc01e0001)),
            ((0x0, 0x2a, 0x8), (0x100, 0x10, 0x2a0001), (0x101, 0xc02a0001)), ((0x0, 0x36, 0x8), (0x100, 0x10, 0x360001), (0x101, 0xc0360001)),
            ((0x0, 0x36, 0x9), (0x100, 0x0, 0x1360001), (0x101, 0x81360001)), ((0x0, 0x1d, 0x8), (0x100, 0x11, 0x1d0001), (0x101, 0xc01d0001)),
            ((0x0, 0x1d, 0x9), (0x100, 0x11, 0x11d0001), (0x101, 0xc11d0001)), ((0x0, 0xe01d, 0x8), (0x100, 0x11, 0x1d0001), (0x101, 0xc01d0001)),
            ((0x0, 0x38, 0x8), (0x104, 0x12, 0x20380001), (0x105, 0xc0380001)), ((0x0, 0x38, 0x9), (0x104, 0x12, 0x21380001), (0x105, 0xc1380001)),
            ((0x0, 0x1c, 0x8), (0x100, 0xd, 0x1c0001), (0x101, 0xc01c0001)), ((0x0, 0x1c, 0x9), (0x100, 0xd, 0x11c0001), (0x101, 0xc11c0001)),
            ((0x0, 0x4b, 0x8), (0x100, 0x25, 0x4b0001), (0x101, 0xc04b0001)), ((0x0, 0x4b, 0x9), (0x100, 0x25, 0x14b0001), (0x101, 0xc14b0001)),
            ((0x0, 0x52, 0x8), (0x100, 0x2d, 0x520001), (0x101, 0xc0520001)), ((0x0, 0x52, 0x9), (0x100, 0x2d, 0x1520001), (0x101, 0xc1520001)),
            ((0x0, 0x9e, 0x8), (0x100, 0x41, 0x1e0001), (0x101, 0xc01e0001)), ((0x0, 0x7f, 0x8), (0x100, 0xff, 0x7f0001), (0x101, 0xc07f0001)),
            ((0x0, 0x0, 0x8), (0x100, 0xff, 0x1), (0x101, 0xc0000001)), ((0x0, 0x17c, 0x4), (0x100, 0xe7, 0x1), (0x101, 0xc0000001)),
            ((0x0, 0x0, 0x0), (0x100, 0x0, 0x1), (0x101, 0x80000001)),
        ];
        assert_eq!(windows.len(), 61);
        for &((vk, scan, flags), press, release) in windows {
            let mut seen = Vec::new();
            for flags in [flags, flags | 2] {
                inject(&ctx, &[(Injected::Key { vk, scan, flags }, 0, 0)]);
                while call(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0, 0, 1]) != 0 {
                    let message = user::read_message(&mut memory, MSG);
                    if (0x100..=0x105).contains(&message.message) && !matches!(message.message, 0x102 | 0x103) {
                        seen.push((message.message, message.wparam, message.lparam));
                    }
                }
            }
            assert_eq!(seen, vec![press, (release.0, press.1, release.1)], "SendInput of vk {vk:#x} scan {scan:#x} flags {flags:#x}");
        }
        // The six where GetKeyState's side is not the key's (the flag's)
        // while GetAsyncKeyState's is: through the queue, as a program
        // sees them handling the WM_KEYDOWN.
        for (vk, flags, state, asynchronous) in [(0x10u16, 1u32, 0xA1, 0xA0), (0xA0, 1, 0xA1, 0xA0), (0xA2, 1, 0xA3, 0xA2), (0xA3, 0, 0xA2, 0xA3), (0xA4, 1, 0xA5, 0xA4), (0xA5, 0, 0xA4, 0xA5)] {
            inject(&ctx, &[(Injected::Key { vk, scan: 0, flags }, 0, 0)]);
            assert_eq!(call(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0, 0, 1]), 1);
            let down = |name: &str, memory: &mut Hooks, key: u32| call(&ctx, memory, name, &[key]) & 0x8000 != 0;
            for key in [state, asynchronous] {
                assert_eq!(down("GetKeyState", &mut memory, key), key == state, "GetKeyState({key:#x}) after vk {vk:#x} flags {flags}");
                assert_eq!(down("GetAsyncKeyState", &mut memory, key), key == asynchronous, "GetAsyncKeyState({key:#x}) after vk {vk:#x} flags {flags}");
            }
            inject(&ctx, &[(Injected::Key { vk, scan: 0, flags: flags | 2 }, 0, 0)]);
            while call(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0, 0, 1]) != 0 {}
            assert!(!down("GetKeyState", &mut memory, state) && !down("GetAsyncKeyState", &mut memory, asynchronous));
        }
        // Two keys typed without a scan code, both in the queue before
        // the first is translated: each key's character comes after its
        // own WM_KEYDOWN (they are not told apart by the lParam's scan
        // code, which is 0 for both).
        inject(&ctx, &[(Injected::Key { vk: 0x4A, scan: 0, flags: 0 }, 0, 0), (Injected::Key { vk: 0x4B, scan: 0, flags: 0 }, 0, 0)]);
        let mut seen = Vec::new();
        while call(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0, 0, 1]) != 0 {
            let message = user::read_message(&mut memory, MSG);
            seen.push((message.message, message.wparam));
            call(&ctx, &mut memory, "TranslateMessage", &[MSG]);
        }
        assert_eq!(seen, vec![(0x100, 0x4A), (0x102, u32::from(b'j')), (0x100, 0x4B), (0x102, u32::from(b'k'))]);
        // A modal loop of OTW's takes the key before it is a message:
        // the same lParam.
        let gui = GuiState::default();
        let typed = |vk: u16, scan: u16, flags: u32| raw_message(&gui, 0x10, &injected_key(&gui, vk, scan, flags).0).map(|m| (m.wparam, m.lparam));
        assert_eq!((typed(0x41, 0, 0), typed(0x25, 0x4B, 1), typed(0xA1, 0, 1), typed(0x41, 0x55, 2)), (Some((0x41, 1)), Some((0x25, 0x014B_0001)), Some((0x10, 1)), Some((0x41, 0xC055_0001))));
    }

    /// A WH_MSGFILTER answer that takes Escape's press, as HOOKS.EXE's.
    fn takes_escape(func: u32, _args: &[u32], msg: &[u8]) -> Option<u32> {
        (func == FILTER && u32_at(msg, 4) == user::WM_KEYDOWN && u32_at(msg, 8) == 0x1B).then_some(1)
    }

    fn press(vk: u32) -> [RawInput; 2] {
        [RawInput::Key { vk, down: true, ch: None, origin: None, given: None }, RawInput::Key { vk, down: false, ch: None, origin: None, given: None }]
    }

    /// #802 (HOOKS.EXE's P): TrackPopupMenu's loop gives each key to the
    /// thread's WH_MSGFILTER hooks as a message (MSGF_MENU) first: with
    /// Escape taken there, Down and Enter choose the first item; without
    /// the hook Escape ends the menu.
    #[test]
    fn a_menu_loop_asks_the_message_filter_first() {
        const ITEM: u32 = 0x20_0000;
        for hooked in [false, true] {
            let thread = 4120;
            let ctx = with_window(thread);
            let mut memory = Hooks { thread, answer: Some(Box::new(takes_escape)), ..Default::default() };
            if hooked {
                set_hook(&ctx, &mut memory, WH_MSGFILTER, FILTER, thread);
            }
            memory.write_bytes(ITEM, b"&Item\0").unwrap();
            let menu = call(&ctx, &mut memory, "CreatePopupMenu", &[]);
            call(&ctx, &mut memory, "AppendMenuA", &[menu, 0, 101, ITEM]);
            call(&ctx, &mut memory, "AppendMenuA", &[menu, 0, 102, ITEM]);
            for event in [press(0x1B), press(0x28), press(0x0D)].concat() {
                ctx.shared.borrow_mut().gui.push_input(event);
            }
            let chosen = call(&ctx, &mut memory, "TrackPopupMenu", &[menu, 0x100, 150, 150, 0, 0x10, 0]);
            assert_eq!(chosen, if hooked { 101 } else { 0 }, "hooked {hooked}");
            if hooked {
                let asked: Vec<(u32, u32)> = memory.calls.iter().filter(|c| c.0 == FILTER).map(|c| (c.1[0], u32_at(&c.2, 4))).collect();
                assert_eq!(asked.iter().filter(|(_, m)| *m == user::WM_KEYDOWN).count(), 3, "{asked:x?}");
                assert!(asked.iter().all(|(code, _)| *code == MSGF_MENU));
            }
        }
    }

    /// #801, #802 (HOOKS.EXE's V, from the caption here): the move loop
    /// gives its input to the message filter (MSGF_SIZE) and asks
    /// HCBT_MOVESIZE with the new rectangle at its end; a refusal puts the
    /// window back, a filter taking the move leaves it where it was.
    #[test]
    fn a_move_loop_asks_the_filter_and_hcbt_movesize() {
        let thread = 4120;
        let drag = |memory: &mut Hooks, ctx: &ApiContext| {
            ctx.shared.borrow_mut().gui.keys[0x01] = 0x80;
            ctx.shared.borrow_mut().gui.push_input(RawInput::Move { x: 200, y: 150 });
            ctx.shared.borrow_mut().gui.push_input(RawInput::Button { x: 200, y: 150, button: 0, down: false });
            user::move_size_loop(ctx, memory, 0x10, user::HTCAPTION, 150, 110);
            ctx.shared.borrow().gui.window(0x10).map(|w| (w.x, w.y)).unwrap()
        };
        let ctx = with_window(thread);
        let mut memory = Hooks { thread, ..Default::default() };
        assert_eq!(drag(&mut memory, &ctx), (150, 140), "no hooks: moved");

        let ctx = with_window(thread);
        let mut memory = Hooks { thread, ..Default::default() };
        set_hook(&ctx, &mut memory, WH_CBT, CBT, thread);
        set_hook(&ctx, &mut memory, WH_MSGFILTER, FILTER, thread);
        memory.answers.insert(CBT, 1);
        assert_eq!(drag(&mut memory, &ctx), (100, 100), "HCBT_MOVESIZE refused: back");
        let moved: Vec<_> = memory.calls.iter().filter(|c| c.0 == CBT && c.1[0] == HCBT_MOVESIZE).collect();
        assert_eq!(moved.len(), 1);
        assert_eq!((moved[0].1[1], u32_at(&moved[0].2, 0), u32_at(&moved[0].2, 4)), (0x10, 150, 140), "the new rectangle");
        let filtered: Vec<(u32, u32)> = memory.calls.iter().filter(|c| c.0 == FILTER).map(|c| (c.1[0], u32_at(&c.2, 4))).collect();
        assert_eq!(filtered, vec![(MSGF_SIZE, user::WM_MOUSEMOVE), (MSGF_SIZE, 0x0202)]);

        // The filter takes the move: never followed.
        let ctx = with_window(thread);
        let mut memory = Hooks { thread, ..Default::default() };
        set_hook(&ctx, &mut memory, WH_MSGFILTER, FILTER, thread);
        memory.answer = Some(Box::new(|func, _, msg| (func == FILTER && u32_at(msg, 4) == user::WM_MOUSEMOVE).then_some(1)));
        assert_eq!(drag(&mut memory, &ctx), (100, 100));
    }

    /// #802 (HOOKS.EXE's M): a dialog's modal loop (DialogBox,
    /// MessageBox) gives each message to the message filter first
    /// (MSGF_DIALOGBOX); one taken is neither the dialog's nor
    /// dispatched, nor translated (its characters go).
    #[test]
    fn a_dialog_loop_asks_the_message_filter_first() {
        const PROC: u32 = 0x5800_6000;
        let thread = 4120;
        for taken in [true, false] {
            let ctx = with_window(thread);
            ctx.shared.borrow_mut().gui.windows[0].wndproc = PROC;
            let mut memory = Hooks { thread, answer: Some(Box::new(takes_escape)), ..Default::default() };
            set_hook(&ctx, &mut memory, WH_MSGFILTER, FILTER, thread);
            let key = key(user::WM_KEYDOWN, if taken { 0x1B } else { 0x41 }, 0x0001_0001);
            ctx.shared.borrow_mut().gui.pending_chars.push_back(GuestMessage { message: user::WM_CHAR, ..key }.into());
            crate::win32::controls::dialog_loop_message(&ctx, &mut memory, 0x10, key);
            assert_eq!(memory.calls[0].1[0], MSGF_DIALOGBOX);
            assert_eq!(memory.calls.iter().any(|c| c.0 == PROC), !taken, "taken {taken}");
            if taken {
                assert!(ctx.shared.borrow().gui.pending_chars.is_empty());
            }
        }
    }

    /// #801: a modal loop's input goes past WH_KEYBOARD and WH_MOUSE too
    /// (Windows' loops take it with PeekMessage); one refused there never
    /// reaches the message filter.
    #[test]
    fn a_modal_loops_input_goes_past_the_input_hooks() {
        let thread = 4120;
        let ctx = with_window(thread);
        let mut memory = Hooks { thread, ..Default::default() };
        set_hook(&ctx, &mut memory, WH_MOUSE, MOUSE, thread);
        set_hook(&ctx, &mut memory, WH_MSGFILTER, FILTER, thread);
        memory.answers.insert(MOUSE, 1);
        assert!(filter_raw(&ctx, &mut memory, MSGF_MENU, 0x10, &RawInput::Button { x: 120, y: 120, button: 0, down: true }));
        assert_eq!(memory.calls.iter().map(|c| (c.0, c.1[0], c.1[1])).collect::<Vec<_>>(), vec![(MOUSE, HC_ACTION, 0x0201)]);
        memory.answers.insert(MOUSE, 0);
        assert!(!filter_raw(&ctx, &mut memory, MSGF_MENU, 0x10, &RawInput::Button { x: 120, y: 120, button: 0, down: false }));
        assert_eq!(memory.calls.iter().map(|c| c.0).collect::<Vec<_>>(), vec![MOUSE, MOUSE, FILTER]);
    }

    // ── What HOOKS.EXE and HOOKS32.EXE printed (scripts/guests/hooks.c;
    // #801, #802, #840, #893): the program's hook procedures stand here
    // as `hooks_exe_answers`, its lines as `hooks_exe_lines`. ──

    const LLKEYS: u32 = 0x5800_7000;
    const LLMOUSE: u32 = 0x5800_8000;
    const WNDPROC: u32 = 0x5800_9000;
    const WS_POPUP_VISIBLE: u32 = 0x9000_0000;
    const WS_VSCROLL: u32 = 0x0020_0000;

    /// What HOOKS.EXE's hooks refuse: WH_KEYBOARD the B key, WH_MOUSE the
    /// right button's press, WH_CBT the end of a move, WH_MSGFILTER
    /// Escape's press, WH_KEYBOARD_LL the L key.
    fn hooks_exe_answers(func: u32, args: &[u32], s: &[u8]) -> Option<u32> {
        let field = |at: usize| if s.len() >= at + 4 { u32_at(s, at) } else { 0 };
        let refused = match func {
            KEYS => args[1] == 0x42,
            MOUSE => args[1] == 0x0204,
            CBT => args[0] == HCBT_MOVESIZE,
            FILTER => field(4) == user::WM_KEYDOWN && field(8) == 0x1B,
            LLKEYS => field(0) == 0x4C,
            _ => false,
        };
        refused.then_some(1)
    }

    /// The lines HOOKS.EXE's hooks print for the calls they got: "key CODE
    /// VK UP", "mouse CODE MSG HIT" (no moves), "cbt CODE A B", "filter
    /// CODE MSG WPARAM" (key presses and the left button), "llkey MSG VK"
    /// (presses), "llmouse MSG" (right presses), and its window
    /// procedure's "vscroll-end" (WM_VSCROLL, SB_ENDSCROLL).
    fn hooks_exe_lines(calls: &[(u32, Vec<u32>, Vec<u8>)]) -> Vec<String> {
        let mut lines = Vec::new();
        for (func, args, s) in calls {
            let field = |at: usize| if s.len() >= at + 4 { u32_at(s, at) } else { 0 };
            match *func {
                KEYS => lines.push(format!("key {:x} {:x} {}", args[0], args[1], args[2] >> 31)),
                MOUSE if args[1] != 0x200 && args[1] != 0xA0 => lines.push(format!("mouse {:x} {:x} {:x}", args[0], args[1], field(12))),
                CBT if args[0] == HCBT_KEYSKIPPED => lines.push(format!("cbt 7 {:x} 0", args[1])),
                CBT if args[0] == HCBT_CLICKSKIPPED => lines.push(format!("cbt 6 {:x} {:x}", args[1], field(12))),
                CBT if args[0] == HCBT_MOVESIZE => lines.push(format!("cbt 0 {:x} {:x}", field(0), field(4))),
                FILTER if [user::WM_KEYDOWN, 0x0201, 0x0202].contains(&field(4)) => lines.push(format!("filter {:x} {:x} {:x}", args[0], field(4), field(8))),
                LLKEYS if field(8) & 0x80 == 0 => lines.push(format!("llkey {:x} {:x}", args[1], field(0))),
                LLMOUSE if args[1] == 0x0204 => lines.push("llmouse 204".to_string()),
                WNDPROC if args[1] == 0x0115 && args[2] & 0xFFFF == 8 => lines.push("vscroll-end".to_string()),
                _ => {}
            }
        }
        lines
    }

    /// HOOKS.EXE's message loop: each message taken (its hooks' lines
    /// first), what its window procedure prints for it, TranslateMessage.
    fn hooks_exe_pump(ctx: &ApiContext, memory: &mut Hooks, lines: &mut Vec<String>) {
        for _ in 0..64 {
            let got = call(ctx, memory, "PeekMessageA", &[MSG, 0, 0, 0, 1]);
            lines.extend(hooks_exe_lines(&std::mem::take(&mut memory.calls)));
            if got == 0 {
                let gui = &ctx.shared.borrow().gui;
                if gui.held.is_empty() && gui.input.is_empty() {
                    return;
                }
                continue;
            }
            let message = user::read_message(memory, MSG);
            match message.message {
                user::WM_KEYDOWN => lines.push(format!("wnd-key {:x}", message.wparam)),
                user::WM_CHAR => lines.push(format!("wnd-char {:x}", message.wparam)),
                0x0201 => lines.push("wnd-lbutton".to_string()),
                0x0204 => lines.push("wnd-rbutton".to_string()),
                _ => {}
            }
            call(ctx, memory, "TranslateMessage", &[MSG]);
        }
        panic!("the loop never ran dry: {lines:?}");
    }

    /// HOOKS.EXE's window (a popup at 100,100, 300 x 200, with a vertical
    /// scroll bar of 0..100) and the hooks named, set as it sets them.
    fn hooks_exe(thread: u32, hooks: &[(i32, u32)]) -> (ApiContext, Hooks) {
        // (Its window procedure passes what it does not print on to
        // DefWindowProcA, which is the window's procedure here: the hit
        // tests are OTW's.)
        const DEFAULT: u32 = 0x7000_1000;
        let ctx = ApiContext {
            procs: std::rc::Rc::new([(DEFAULT, "DefWindowProcA".to_string())].into_iter().collect()),
            builtin: std::rc::Rc::new([("DefWindowProcA".to_string(), DEFAULT)].into_iter().collect()),
            ..with_window(thread)
        };
        {
            let gui = &mut ctx.shared.borrow_mut().gui;
            gui.windows[0].wndproc = DEFAULT;
            gui.windows[0].style = WS_POPUP_VISIBLE | WS_VSCROLL;
            gui.windows[0].scroll[1] = (0, 100, 0, 0);
            gui.focus_hwnd = 0x10;
            gui.screen = (1024, 768);
        }
        let mut memory = Hooks { thread, answer: Some(Box::new(hooks_exe_answers)), ..Default::default() };
        for &(kind, proc_va) in hooks {
            let all_threads = kind == WH_KEYBOARD_LL || kind == WH_MOUSE_LL;
            assert_ne!(set_hook(&ctx, &mut memory, kind, proc_va, if all_threads { 0 } else { thread }), 0);
        }
        (ctx, memory)
    }

    /// #801 (HOOKS.EXE's A, B, L, a left click, a right click and the
    /// press on its scroll bar): a key
    /// goes past WH_KEYBOARD_LL as it is typed, then past WH_KEYBOARD as
    /// the loop takes it, then to the window, its character after it; B
    /// refused by WH_KEYBOARD, down and up, is HCBT_KEYSKIPPED each time
    /// and no character; L refused by WH_KEYBOARD_LL is never a message.
    /// A left click goes past WH_MOUSE (HTCLIENT); a right press refused
    /// there is HCBT_CLICKSKIPPED, its release goes on; a press on the
    /// scroll bar is WM_NCLBUTTONDOWN with HTVSCROLL for the hook.
    #[test]
    fn typed_keys_and_clicks_go_past_the_hooks_in_the_order_hooks_exe_saw() {
        let _desktop = crate::win32::llhook::TestDesktop::new();
        let all = [(WH_KEYBOARD, KEYS), (WH_MOUSE, MOUSE), (WH_CBT, CBT), (WH_MSGFILTER, FILTER), (WH_KEYBOARD_LL, LLKEYS), (WH_MOUSE_LL, LLMOUSE)];
        let (ctx, mut memory) = hooks_exe(4120, &all);
        let mut lines = vec![format!("hooks {}", all.len())];
        let hold = |event: RawInput| crate::win32::llhook::hold_or_push(&mut ctx.shared.borrow_mut().gui, event, Default::default());
        for (vk, ch) in [(0x41, 'a'), (0x42, 'b'), (0x4C, 'l')] {
            hold(RawInput::Key { vk, down: true, ch: Some(ch as u32), origin: None, given: None });
            hold(RawInput::Key { vk, down: false, ch: None, origin: None, given: None });
            hooks_exe_pump(&ctx, &mut memory, &mut lines);
        }
        for (x, y, button, release) in [(150, 150, 0, true), (150, 150, 1, true), (392, 120, 0, false)] {
            hold(RawInput::Move { x, y });
            hold(RawInput::Button { x, y, button, down: true });
            if release {
                hold(RawInput::Button { x, y, button, down: false });
            }
            hooks_exe_pump(&ctx, &mut memory, &mut lines);
        }
        #[rustfmt::skip]
        let expected = [
            "hooks 6",
            "llkey 100 41", "key 0 41 0", "wnd-key 41", "wnd-char 61", "key 0 41 1",
            "llkey 100 42", "key 0 42 0", "cbt 7 42 0", "key 0 42 1", "cbt 7 42 0",
            "llkey 100 4c",
            "mouse 0 201 1", "wnd-lbutton", "mouse 0 202 1",
            "llmouse 204", "mouse 0 204 1", "cbt 6 204 1", "mouse 0 205 1",
            "mouse 0 a1 7",
        ];
        assert_eq!(lines, expected);
    }

    /// #801, #802 (HOOKS.EXE's V): the window menu's Move by the keyboard
    /// (WM_SYSCOMMAND, SC_MOVE) gives each key to WH_KEYBOARD, then to
    /// the message filter with MSGF_SIZE; Right moves the window 11 to
    /// the right (as Windows does, #994: user940.c `994`, run
    /// 50504955567), Enter ends the move, which asks HCBT_MOVESIZE with
    /// the new rectangle (111, 100): refused, the window is back at 100.
    /// Enter's release is the program's own loop's.
    #[test]
    fn a_keyboard_move_asks_the_filter_and_hcbt_movesize_as_hooks_exe_saw() {
        let (ctx, mut memory) = hooks_exe(4120, &[(WH_KEYBOARD, KEYS), (WH_CBT, CBT), (WH_MSGFILTER, FILTER)]);
        ctx.shared.borrow_mut().gui.windows[0].style = WS_POPUP_VISIBLE;
        for event in [press(0x27), press(0x0D)].concat() {
            ctx.shared.borrow_mut().gui.push_input(event);
        }
        ctx.shared.borrow_mut().gui.script = Some(["t 30"].map(String::from).into());
        call(&ctx, &mut memory, "DefWindowProcA", &[0x10, 0x0112, 0xF010, 0]);
        let mut lines = hooks_exe_lines(&std::mem::take(&mut memory.calls));
        lines.push(format!("moved {:x}", ctx.shared.borrow().gui.window(0x10).unwrap().x));
        ctx.shared.borrow_mut().gui.script = None;
        hooks_exe_pump(&ctx, &mut memory, &mut lines);
        assert_eq!(lines, ["key 0 27 0", "filter 4 100 27", "key 0 27 1", "key 0 d 0", "filter 4 100 d", "cbt 0 6f 64", "moved 64", "key 0 d 1"]);
    }

    /// #802 (HOOKS.EXE's drag of its scroll bar's thumb): the press
    /// (WM_NCLBUTTONDOWN, HTVSCROLL) starts the scroll bar's loop, whose
    /// input goes past WH_MOUSE and then the message filter with
    /// MSGF_SCROLLBAR as the messages it would be (the release:
    /// WM_LBUTTONUP); the window gets SB_ENDSCROLL at the end.
    #[test]
    fn a_scroll_bars_loop_asks_the_message_filter_as_hooks_exe_saw() {
        let (ctx, mut memory) = hooks_exe(4120, &[(WH_MOUSE, MOUSE), (WH_MSGFILTER, FILTER)]);
        {
            let gui = &mut ctx.shared.borrow_mut().gui;
            gui.windows[0].wndproc = WNDPROC;
            gui.keys[0x01] = 0x80;
            gui.push_input(RawInput::Move { x: 392, y: 200 });
            gui.push_input(RawInput::Button { x: 392, y: 200, button: 0, down: false });
            gui.script = Some(["t 30"].map(String::from).into());
        }
        call(&ctx, &mut memory, "DefWindowProcA", &[0x10, 0x00A1, 7, user::make_long(392, 120)]);
        assert_eq!(hooks_exe_lines(&memory.calls), ["mouse 0 202 1", "filter 5 202 0", "vscroll-end"]);
        let tracked: Vec<u32> = memory.calls.iter().filter(|c| c.0 == WNDPROC && c.1[1] == 0x0115).map(|c| c.1[2] & 0xFFFF).collect();
        assert_eq!(tracked.first(), Some(&5), "SB_THUMBTRACK as the thumb is dragged: {tracked:?}");
    }

    /// #840, #848: GetKeyState and GetAsyncKeyState of Shift, Ctrl and Alt
    /// while a key SendInput typed is down, as Windows Server 2025 gave
    /// them to `HOOKS.EXE inject` (windows-oracle run 50322233212, the
    /// same for the 32-bit and the 64-bit program): each "inj-case N VK
    /// SCAN FLAGS" that names one of them and its "inj-state VK G L R AG
    /// AL AR" (the key without a side, the left and the right one, by
    /// GetKeyState and then by GetAsyncKeyState; 1: down), all 33; and
    /// its "inj-map VK SCAN" lines, MapVirtualKeyA(VK, MAPVK_VK_TO_VSC).
    /// (The hook's "inj-ll" and the window's "inj-wnd" lines are
    /// a_hook_gets_sendinputs_scan_code_and_extended_flag_as_windows_gives_them
    /// and a_window_gets_sendinputs_scan_code_and_extended_flag_in_the_lparam.)
    #[test]
    fn key_states_while_a_sendinput_key_is_down_are_as_windows_gives_them() {
        let _desktop = crate::win32::llhook::TestDesktop::new();
        let thread = 4120;
        let ctx = with_window(thread);
        ctx.shared.borrow_mut().gui.focus_hwnd = 0x10;
        let pid = ctx.shared.borrow().pid;
        crate::win32::foreground::set_by_user(pid, 0x10);
        let mut memory = Hooks { thread, ..Default::default() };
        // (wVk, wScan, dwFlags), the key without a side, then G L R AG AL AR.
        #[rustfmt::skip]
        let windows: &[((u16, u16, u32), u32, [u32; 6])] = &[
            ((0x10, 0x0, 0x0), 0x10, [1, 1, 0, 1, 1, 0]), ((0x10, 0x0, 0x1), 0x10, [1, 0, 1, 1, 1, 0]),
            ((0xa0, 0x0, 0x0), 0x10, [1, 1, 0, 1, 1, 0]), ((0xa0, 0x0, 0x1), 0x10, [1, 0, 1, 1, 1, 0]), ((0xa1, 0x0, 0x0), 0x10, [1, 0, 1, 1, 0, 1]),
            ((0xa1, 0x0, 0x1), 0x10, [1, 0, 1, 1, 0, 1]), ((0x11, 0x0, 0x0), 0x11, [1, 1, 0, 1, 1, 0]), ((0x11, 0x0, 0x1), 0x11, [1, 0, 1, 1, 0, 1]),
            ((0xa2, 0x0, 0x0), 0x11, [1, 1, 0, 1, 1, 0]), ((0xa2, 0x0, 0x1), 0x11, [1, 0, 1, 1, 1, 0]), ((0xa3, 0x0, 0x0), 0x11, [1, 1, 0, 1, 0, 1]),
            ((0xa3, 0x0, 0x1), 0x11, [1, 0, 1, 1, 0, 1]), ((0x12, 0x0, 0x0), 0x12, [1, 1, 0, 1, 1, 0]), ((0x12, 0x0, 0x1), 0x12, [1, 0, 1, 1, 0, 1]),
            ((0xa4, 0x0, 0x0), 0x12, [1, 1, 0, 1, 1, 0]), ((0xa4, 0x0, 0x1), 0x12, [1, 0, 1, 1, 1, 0]), ((0xa5, 0x0, 0x0), 0x12, [1, 1, 0, 1, 0, 1]),
            ((0xa5, 0x0, 0x1), 0x12, [1, 0, 1, 1, 0, 1]), ((0x10, 0x2a, 0x0), 0x10, [1, 1, 0, 1, 1, 0]), ((0x10, 0x36, 0x0), 0x10, [1, 0, 1, 1, 0, 1]),
            ((0xa1, 0x36, 0x0), 0x10, [1, 0, 1, 1, 0, 1]), ((0xa0, 0x36, 0x0), 0x10, [1, 1, 0, 1, 1, 0]), ((0x11, 0x1d, 0x0), 0x11, [1, 1, 0, 1, 1, 0]),
            ((0x11, 0x1d, 0x1), 0x11, [1, 0, 1, 1, 0, 1]), ((0x12, 0x38, 0x1), 0x12, [1, 0, 1, 1, 0, 1]), ((0x0, 0x2a, 0x8), 0x10, [1, 1, 0, 1, 1, 0]),
            ((0x0, 0x36, 0x8), 0x10, [1, 0, 1, 1, 0, 1]), ((0x0, 0x36, 0x9), 0x10, [0, 0, 0, 0, 0, 0]), ((0x0, 0x1d, 0x8), 0x11, [1, 1, 0, 1, 1, 0]),
            ((0x0, 0x1d, 0x9), 0x11, [1, 0, 1, 1, 0, 1]), ((0x0, 0xe01d, 0x8), 0x11, [1, 1, 0, 1, 1, 0]), ((0x0, 0x38, 0x8), 0x12, [1, 1, 0, 1, 1, 0]),
            ((0x0, 0x38, 0x9), 0x12, [1, 0, 1, 1, 0, 1]),
        ];
        assert_eq!(windows.len(), 33);
        for &((vk, scan, flags), family, expected) in windows {
            inject(&ctx, &[(Injected::Key { vk, scan, flags }, 0, 0)]);
            while call(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0, 0, 1]) != 0 {}
            let left = match family {
                0x10 => 0xA0,
                0x11 => 0xA2,
                _ => 0xA4,
            };
            let mut got = [0u32; 6];
            for (i, name) in ["GetKeyState", "GetAsyncKeyState"].into_iter().enumerate() {
                for (k, key) in [family, left, left + 1].into_iter().enumerate() {
                    got[i * 3 + k] = (call(&ctx, &mut memory, name, &[key]) >> 15) & 1;
                }
            }
            assert_eq!(got, expected, "inj-state {family:x} after SendInput of vk {vk:#x} scan {scan:#x} flags {flags:#x}");
            inject(&ctx, &[(Injected::Key { vk, scan, flags: flags | 2 }, 0, 0)]);
            while call(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0, 0, 1]) != 0 {}
        }
        #[rustfmt::skip]
        let mapped: [(u32, u32); 14] = [(0x10, 0x2a), (0xa0, 0x2a), (0xa1, 0x36), (0x11, 0x1d), (0xa2, 0x1d), (0xa3, 0x1d), (0x12, 0x38), (0xa4, 0x38), (0xa5, 0x38), (0x41, 0x1e), (0xd, 0x1c), (0x25, 0x4b), (0x2d, 0x52), (0x60, 0x52)];
        for (vk, scan) in mapped {
            assert_eq!(call(&ctx, &mut memory, "MapVirtualKeyA", &[vk, 0]), scan, "inj-map {vk:x}");
        }
    }
}
