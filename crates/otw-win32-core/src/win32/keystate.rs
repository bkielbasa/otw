//! The keyboard's state as a program sees it.
//!
//! Windows keeps two: the physical (asynchronous) state, which follows the
//! keyboard as its keys go down and up (`GetAsyncKeyState`), and the state
//! of a thread's input (`GetKeyState`, `GetKeyboardState`), which changes
//! only as the thread takes key messages from its queue. A program handling
//! a WM_KEYDOWN asks GetKeyState whether Ctrl or Shift were held with that
//! key, and must get the answer for that key, not for what was typed since.
//!
//! OTW turns the desktop's input into messages lazily, and a program's
//! filtered PeekMessage can turn several keys into messages before it
//! handles the first. Firefox, typing fast (or a script sending Ctrl+L as
//! one burst: Ctrl down, L down, L up, Ctrl up), saw Ctrl already up when
//! it handled the L, and typed an "l" instead of going to the address bar.
//!
//! `GuiState::async_keys` is the physical state, set as input becomes
//! messages (`routed`); `GuiState::keys` is the input's, set as key
//! messages are taken from the queue (`taken`). When the keyboard is known
//! (`held`: the desktop tells of it, or the headless runner's script),
//! GetAsyncKeyState answers from it, and a process that is not the
//! foreground reads it in GetKeyState too (#2088).

pub mod held;

use super::user::{WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP};
use super::{GuestMessage, GuiState};

/// Shift, Ctrl and Alt: the virtual key without a side (VK_SHIFT), the
/// left key's (VK_LSHIFT) and the right one's (VK_RSHIFT), #830. Raw input
/// may name any of the three; key messages carry the one without a side
/// (the side is in their lParam: the scan code, the extended bit), and
/// both states keep all three, the one without a side down while either
/// key is.
const SIDED: [(u32, u32, u32); 3] = [(0x10, 0xA0, 0xA1), (0x11, 0xA2, 0xA3), (0x12, 0xA4, 0xA5)];

/// The virtual key a key message carries for `vk`: VK_SHIFT, VK_CONTROL
/// or VK_MENU for their left and right forms.
pub fn generic(vk: u32) -> u32 {
    SIDED.iter().find(|s| s.1 == vk || s.2 == vk).map_or(vk, |s| s.0)
}

/// The left or right form of `vk` as a low-level keyboard hook gets it:
/// VK_SHIFT, VK_CONTROL and VK_MENU are the left key's unless `right`.
pub fn sided(vk: u32, right: bool) -> u32 {
    SIDED.iter().find(|s| s.0 == vk).map_or(vk, |s| if right { s.2 } else { s.1 })
}

/// The side a key message tells of in its lParam: the right Shift by its
/// scan code (0x36), the right Ctrl and Alt by the extended bit; a
/// message without a scan code tells none.
fn message_key(message: &GuestMessage) -> u32 {
    let scan = (message.lparam >> 16) & 0xFF;
    let extended = message.lparam & 1 << 24 != 0;
    match (message.wparam, scan) {
        (0x10, 0x2A) => 0xA0,
        (0x10, 0x36) => 0xA1,
        (0x11, 0x1D) => 0xA2 + u32::from(extended),
        (0x12, 0x38) => 0xA4 + u32::from(extended),
        (vk, _) => vk,
    }
}

/// A key event became a message: the physical state follows it.
pub fn routed(gui: &mut GuiState, vk: u32, down: bool) {
    change(&mut gui.async_keys, vk, down, true);
}

/// A modal loop took a key or a mouse button from the input (no message
/// comes of it): both states follow at once, each press toggling.
pub fn at_once(gui: &mut GuiState, vk: u32, down: bool) {
    for keys in [&mut gui.keys, &mut gui.async_keys] {
        change(keys, vk, down, true);
    }
}

/// A mouse button `routed` became no message to take (RIDEV_NOLEGACY, a
/// pointer message in its place): GetKeyState's state follows it at once.
pub fn no_message(gui: &mut GuiState, vk: u32, down: bool) {
    change(&mut gui.keys, vk, down, true);
}

/// The virtual key of a mouse button message (VK_LBUTTON, VK_RBUTTON,
/// VK_MBUTTON, VK_XBUTTON1 or 2 by the high word of its wParam), the
/// client area's or the frame's, and whether it presses (a double click
/// too). None for another message.
pub fn button_of(message: &GuestMessage) -> Option<(u32, bool)> {
    let x = || if message.wparam >> 16 == 2 { 0x06 } else { 0x05 };
    Some(match message.message {
        0x0201 | 0x0203 | 0x00A1 | 0x00A3 => (0x01, true),
        0x0202 | 0x00A2 => (0x01, false),
        0x0204 | 0x0206 | 0x00A4 | 0x00A6 => (0x02, true),
        0x0205 | 0x00A5 => (0x02, false),
        0x0207 | 0x0209 | 0x00A7 | 0x00A9 => (0x04, true),
        0x0208 | 0x00A8 => (0x04, false),
        0x020B | 0x020D | 0x00AB | 0x00AD => (x(), true),
        0x020C | 0x00AC => (x(), false),
        _ => return None,
    })
}

/// Whether button `vk` is held for a modal loop of OTW's own (a caption
/// dragged, a scroll bar or a menu followed): down as of the messages
/// taken, and its release not waiting in the queue already (made a
/// message by a PeekMessage meanwhile, which the loop's raw input never
/// sees again: 9ca84f039, Firefox's windows followed the pointer until
/// the next click).
pub fn button_held(gui: &GuiState, vk: u32) -> bool {
    gui.keys[vk as usize & 0xFF] & 0x80 != 0 && !gui.queue.iter().any(|m| button_of(m) == Some((vk, false)))
}

/// The Shift, Ctrl or Alt GetKeyState takes a key a program typed for
/// (SendInput, keybd_event; `key` as its event names it, `extended` its
/// KEYEVENTF_EXTENDEDKEY): the right one with the flag, the left one
/// without, whichever key was named: VK_RCONTROL without the flag is the
/// left Ctrl here (and the right one for GetAsyncKeyState and the
/// low-level hooks, which go by the key), VK_LMENU with it the right Alt.
/// The right Shift is the right one without the flag too (a hook gets it
/// as extended whatever was given). None for another key. Measured on
/// Windows Server 2025 (windows-oracle run 50322233212, `HOOKS.EXE
/// inject`), #848.
pub fn given_side(key: u32, extended: bool) -> Option<u32> {
    let key = key & 0xFF;
    let &(both, _, right) = SIDED.iter().find(|s| s.0 == key || s.1 == key || s.2 == key)?;
    Some(sided(both, extended || key == right && right == 0xA1))
}

/// A key message was queued: what it does not say itself waits here for
/// it to be taken. `side`: for a key a program typed, `given_side`'s key
/// (its lParam is what the program gave, which need not tell the side).
/// `press`: a key-down's key press, which its characters wait under
/// (`GuiState::pending_chars`); 0 for a key-up.
pub fn queued(gui: &mut GuiState, message: &GuestMessage, side: Option<u32>, press: u32) {
    if side.is_none() && press == 0 {
        return;
    }
    // (Messages that left the queue another way leave theirs behind.)
    if gui.queued_keys.len() >= 256 {
        gui.queued_keys.pop_front();
    }
    gui.queued_keys.push_back(super::QueuedKey { message: *message, side, press });
}

/// The key-downs taken whose characters may still be asked for.
const TAKEN_PRESSES: usize = 32;

/// A message was taken from the queue: a key or mouse button message
/// changes the state GetKeyState gives (keys2088.c, #2097: the left, right
/// and first X button pressed over the foreground window are up for it
/// until it takes their message, each press toggling).
pub fn taken(gui: &mut GuiState, message: &GuestMessage) {
    if let Some((vk, down)) = button_of(message) {
        change(&mut gui.keys, vk, down, true);
        return;
    }
    let down = match message.message {
        WM_KEYDOWN | WM_SYSKEYDOWN => true,
        WM_KEYUP | WM_SYSKEYUP => false,
        _ => return,
    };
    // (What it was queued with. The window may be another by now, the
    // one that had the keyboard destroyed.)
    let same = |q: &super::QueuedKey| (q.message.message, q.message.wparam, q.message.lparam) == (message.message, message.wparam, message.lparam);
    let queued = gui.queued_keys.iter().position(same).and_then(|at| gui.queued_keys.remove(at));
    if gui.queue.is_empty() {
        gui.queued_keys.clear();
    }
    // A key a program typed: the side it was queued with.
    let key = queued.and_then(|q| q.side).unwrap_or_else(|| message_key(message));
    change(&mut gui.keys, key, down, true);
    // A key-down: its characters are the ones TranslateMessage gives for
    // it (`user::post_key_chars`). One never asked about is forgotten
    // with its characters once enough keys came after it.
    if let Some(press) = queued.map(|q| q.press).filter(|&press| down && press != 0) {
        gui.taken_presses.push_back((*message, press));
        while gui.taken_presses.len() > TAKEN_PRESSES {
            if let Some((_, old)) = gui.taken_presses.pop_front() {
                gui.pending_chars.retain(|c| c.key != old);
                gui.later_chars.retain(|c| c.key != old);
            }
        }
    }
}

/// The key press of the key-down `hwnd` took (with `lparam`; None: any
/// of its) whose characters TranslateMessage is asked for now: the
/// latest such key-down taken and not asked about yet, which this asks
/// about. None: no such key-down was taken from the input (a message
/// the program made, or the tests').
pub fn translated(gui: &mut GuiState, hwnd: u32, lparam: Option<u32>) -> Option<u32> {
    let at = gui.taken_presses.iter().rposition(|(m, _)| m.hwnd == hwnd && lparam.is_none_or(|l| m.lparam == l))?;
    gui.taken_presses.remove(at).map(|(_, press)| press)
}

/// `vk` down or up in `keys`. A Shift, Ctrl or Alt of one side changes
/// that side's, and the one without a side is down while either is; one
/// without a side goes down as the left key and comes up for both (the
/// shell lets a program's modifiers go that way).
fn change(keys: &mut [u8], vk: u32, down: bool, toggle: bool) {
    let vk = vk & 0xFF;
    let Some(&(both, left, right)) = SIDED.iter().find(|s| s.0 == vk || s.1 == vk || s.2 == vk) else {
        return set(keys, vk, down, toggle);
    };
    if vk != both {
        set(keys, vk, down, toggle);
    } else if down {
        // (Its own byte may be all a program or a test set: the left
        // key's follows.)
        set(keys, left, true, toggle);
    } else {
        set(keys, left, false, toggle);
        set(keys, right, false, toggle);
    }
    let either = [left, right].iter().any(|&side| keys.get(side as usize).is_some_and(|s| s & 0x80 != 0));
    set(keys, both, either, toggle);
}

/// Down (bit 0x80; with `toggle` each press toggles bit 0x01) or up.
fn set(keys: &mut [u8], vk: u32, down: bool, toggle: bool) {
    let Some(state) = keys.get_mut(vk as usize & 0xFF) else {
        return;
    };
    if down {
        // A key held down repeats: it toggles once, when it goes down.
        if toggle && *state & 0x80 == 0 {
            *state ^= 0x01;
        }
        *state |= 0x80;
    } else {
        *state &= !0x80;
    }
}

/// The state of a left or right Shift, Ctrl or Alt (VK_LSHIFT..VK_RMENU)
/// in `keys`, None for another key. Where only the byte without a side is
/// down (a program's SetKeyboardState, a key that came without its side),
/// the key held is the left one.
pub fn side_state(keys: &[u8], vk: usize) -> Option<u8> {
    let &(both, left, right) = SIDED.iter().find(|s| s.1 as usize == vk || s.2 as usize == vk)?;
    let of = |vk: u32| keys.get(vk as usize).copied().unwrap_or(0);
    if vk == left as usize && of(left) & 0x80 == 0 && of(right) & 0x80 == 0 && of(both) & 0x80 != 0 {
        return Some(of(both));
    }
    Some(of(vk as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(message: u32, vk: u32) -> GuestMessage {
        GuestMessage { hwnd: 1, message, wparam: vk, lparam: 0 }
    }

    #[test]
    fn get_key_state_follows_the_messages_taken_not_the_keyboard() {
        // Ctrl+L as one burst: all four events become messages before the
        // program handles the first.
        let mut gui = GuiState::default();
        for (vk, down) in [(0x11, true), (0x4C, true), (0x4C, false), (0x11, false)] {
            routed(&mut gui, vk, down);
        }
        assert_eq!(gui.async_keys[0x11] & 0x80, 0, "the keyboard: Ctrl is up again");
        assert_eq!(gui.keys[0x11] & 0x80, 0, "nothing taken yet");
        taken(&mut gui, &key(WM_KEYDOWN, 0x11));
        assert_ne!(gui.keys[0x11] & 0x80, 0, "Ctrl's own WM_KEYDOWN: held");
        taken(&mut gui, &key(WM_KEYDOWN, 0x4C));
        assert_ne!(gui.keys[0x11] & 0x80, 0, "the L came with Ctrl held");
        assert_ne!(gui.keys[0x4C] & 0x80, 0);
        taken(&mut gui, &key(WM_KEYUP, 0x4C));
        assert_eq!(gui.keys[0x4C] & 0x80, 0);
        assert_ne!(gui.keys[0x11] & 0x80, 0, "Ctrl still held until its own WM_KEYUP");
        taken(&mut gui, &key(WM_KEYUP, 0x11));
        assert_eq!(gui.keys[0x11] & 0x80, 0);
    }

    #[test]
    fn system_keys_count_and_other_messages_do_not() {
        let mut gui = GuiState::default();
        taken(&mut gui, &key(WM_SYSKEYDOWN, 0x12));
        assert_ne!(gui.keys[0x12] & 0x80, 0, "Alt");
        taken(&mut gui, &key(0x0102, 0x12)); // WM_CHAR
        taken(&mut gui, &key(0x0200, 0x12)); // WM_MOUSEMOVE
        assert_ne!(gui.keys[0x12] & 0x80, 0);
        taken(&mut gui, &key(WM_SYSKEYUP, 0x12));
        assert_eq!(gui.keys[0x12], 0x01, "up; toggled once");
    }

    #[test]
    fn a_held_key_toggles_once() {
        let mut gui = GuiState::default();
        for _ in 0..3 {
            taken(&mut gui, &key(WM_KEYDOWN, 0x14));
        }
        assert_eq!(gui.keys[0x14], 0x81);
        taken(&mut gui, &key(WM_KEYUP, 0x14));
        taken(&mut gui, &key(WM_KEYDOWN, 0x14));
        assert_eq!(gui.keys[0x14], 0x80, "the second press toggles back");
    }

    #[test]
    fn input_a_modal_loop_takes_changes_both_at_once() {
        let mut gui = GuiState::default();
        at_once(&mut gui, 0x01, true);
        assert_eq!((gui.keys[0x01], gui.async_keys[0x01]), (0x81, 0x81), "pressed: toggled");
        at_once(&mut gui, 0x01, false);
        assert_eq!((gui.keys[0x01], gui.async_keys[0x01]), (0x01, 0x01));
    }

    /// #2097: each button's message, the client area's and the frame's,
    /// presses or lets go its button; GetKeyState follows as it is taken,
    /// each press toggling (keys2088.c round 2097: the right button
    /// FF81 once its WM_RBUTTONDOWN is taken, 0001 after its up).
    #[test]
    fn a_button_message_taken_changes_its_buttons_state() {
        let cases = [
            (0x0201, 0, (0x01, true)),
            (0x0203, 0, (0x01, true)),
            (0x0202, 0, (0x01, false)),
            (0x00A1, 2, (0x01, true)),
            (0x00A2, 2, (0x01, false)),
            (0x0204, 0, (0x02, true)),
            (0x00A5, 2, (0x02, false)),
            (0x0208, 0, (0x04, false)),
            (0x020B, 0x0001_0020, (0x05, true)),
            (0x020C, 0x0002_0000, (0x06, false)),
            (0x00AB, 0x0002_0002, (0x06, true)),
        ];
        for (message, wparam, expected) in cases {
            assert_eq!(button_of(&GuestMessage { hwnd: 1, message, wparam, lparam: 0 }), Some(expected), "{message:#x}");
        }
        assert_eq!(button_of(&key(0x0200, 0)), None, "a move");
        let mut gui = GuiState::default();
        let rbutton = |message| GuestMessage { hwnd: 1, message, wparam: 2, lparam: 0 };
        routed(&mut gui, 0x02, true);
        assert_eq!((gui.keys[0x02], gui.async_keys[0x02]), (0, 0x81), "routed: the keyboard's only");
        gui.queue.push_back(rbutton(0x0204));
        taken(&mut gui, &rbutton(0x0204));
        assert_eq!(gui.keys[0x02], 0x81, "A P: rbutton FF81");
        taken(&mut gui, &rbutton(0x0205));
        assert_eq!(gui.keys[0x02], 0x01, "A P: rbutton 0001");
    }

    /// A modal loop of OTW's own holds a button while it is down for the
    /// messages taken and its release is not queued already.
    #[test]
    fn a_button_is_held_until_its_release_is_taken_or_queued() {
        let mut gui = GuiState::default();
        assert!(!button_held(&gui, 0x01));
        taken(&mut gui, &key(0x0201, 1));
        assert!(button_held(&gui, 0x01));
        gui.queue.push_back(key(0x0205, 0));
        assert!(button_held(&gui, 0x01), "another button's release");
        gui.queue.push_back(key(0x00A2, 2));
        assert!(!button_held(&gui, 0x01), "its release waits");
        gui.queue.clear();
        taken(&mut gui, &key(0x0202, 0));
        assert!(!button_held(&gui, 0x01));
    }

    fn key_at(message: u32, vk: u32, scan: u32, extended: bool) -> GuestMessage {
        GuestMessage { hwnd: 1, message, wparam: vk, lparam: 1 | scan << 16 | u32::from(extended) << 24 }
    }

    /// #830: raw input names the left or right Shift, Ctrl and Alt; both
    /// states keep each side and the key without one, down while either
    /// is.
    #[test]
    fn the_left_and_right_keys_are_kept_apart() {
        let mut gui = GuiState::default();
        routed(&mut gui, 0xA1, true);
        assert_eq!((gui.async_keys[0x10], gui.async_keys[0xA0], gui.async_keys[0xA1]), (0x81, 0, 0x81), "the right Shift");
        routed(&mut gui, 0xA0, true);
        routed(&mut gui, 0xA1, false);
        assert_eq!((gui.async_keys[0x10] & 0x80, gui.async_keys[0xA0] & 0x80, gui.async_keys[0xA1] & 0x80), (0x80, 0x80, 0), "the left one still held");
        routed(&mut gui, 0xA0, false);
        assert_eq!(gui.async_keys[0x10] & 0x80, 0);
        // A key without a side is the left one going down, and comes up
        // for both.
        routed(&mut gui, 0x11, true);
        assert_eq!((gui.async_keys[0x11] & 0x80, gui.async_keys[0xA2] & 0x80, gui.async_keys[0xA3] & 0x80), (0x80, 0x80, 0));
        routed(&mut gui, 0xA3, true);
        routed(&mut gui, 0x11, false);
        assert_eq!((gui.async_keys[0x11] & 0x80, gui.async_keys[0xA2] & 0x80, gui.async_keys[0xA3] & 0x80), (0, 0, 0));
        assert_eq!((generic(0xA5), generic(0xA0), generic(0x41)), (0x12, 0x10, 0x41));
        assert_eq!((sided(0x12, false), sided(0x12, true), sided(0x10, true), sided(0xA2, true), sided(0x41, true)), (0xA4, 0xA5, 0xA1, 0xA2, 0x41));
    }

    /// GetKeyState's side comes from the key message taken: VK_SHIFT with
    /// the right Shift's scan code, VK_CONTROL and VK_MENU with the
    /// extended bit.
    #[test]
    fn a_key_message_tells_its_side_in_its_lparam() {
        let mut gui = GuiState::default();
        taken(&mut gui, &key_at(WM_KEYDOWN, 0x10, 0x36, false));
        assert_eq!((gui.keys[0x10] & 0x80, gui.keys[0xA0] & 0x80, gui.keys[0xA1] & 0x80), (0x80, 0, 0x80));
        taken(&mut gui, &key_at(WM_KEYDOWN, 0x10, 0x2A, false));
        taken(&mut gui, &key_at(WM_KEYUP, 0x10, 0x36, false));
        assert_eq!((gui.keys[0x10] & 0x80, gui.keys[0xA0] & 0x80, gui.keys[0xA1] & 0x80), (0x80, 0x80, 0), "the left Shift's stays");
        taken(&mut gui, &key_at(WM_KEYUP, 0x10, 0x2A, false));
        assert_eq!(gui.keys[0x10] & 0x80, 0);
        taken(&mut gui, &key_at(WM_KEYDOWN, 0x11, 0x1D, true));
        taken(&mut gui, &key_at(WM_SYSKEYDOWN, 0x12, 0x38, true));
        assert_eq!((side_state(&gui.keys, 0xA2), side_state(&gui.keys, 0xA3)), (Some(0), Some(0x81)), "the right Ctrl");
        assert_eq!((side_state(&gui.keys, 0xA4), side_state(&gui.keys, 0xA5)), (Some(0), Some(0x81)), "the right Alt");
        assert_eq!(side_state(&gui.keys, 0x11), None);
        // Only the byte without a side set: the left key.
        let mut keys = [0u8; 256];
        keys[0x11] = 0x81;
        assert_eq!((side_state(&keys, 0xA2), side_state(&keys, 0xA3)), (Some(0x81), Some(0)));
    }

    /// #848: for a key SendInput typed, GetKeyState's side is the
    /// extended flag's, GetAsyncKeyState's the key's. The six cases of
    /// windows-oracle run 50322233212 where they differ (its cases 2, 4,
    /// a, b, 10, 11), each (wVk, KEYEVENTF_EXTENDEDKEY) with Windows'
    /// "inj-state" answers: GetKeyState of the key, its left and its
    /// right form, then GetAsyncKeyState of the three.
    #[test]
    fn a_typed_keys_side_is_its_extended_flags_for_get_key_state() {
        let windows: [(u32, bool, [bool; 6]); 9] = [
            (0x10, true, [true, false, true, true, true, false]),
            (0xA0, true, [true, false, true, true, true, false]),
            (0xA2, true, [true, false, true, true, true, false]),
            (0xA3, false, [true, true, false, true, false, true]),
            (0xA4, true, [true, false, true, true, true, false]),
            (0xA5, false, [true, true, false, true, false, true]),
            // And where they agree: the right Shift without the flag, a
            // left key without, a right one with.
            (0xA1, false, [true, false, true, true, false, true]),
            (0xA2, false, [true, true, false, true, true, false]),
            (0xA5, true, [true, false, true, true, false, true]),
        ];
        for (key, extended, expected) in windows {
            let mut gui = GuiState::default();
            let vk = generic(key);
            // (As `user::route_input` queues it: the lParam as given, the
            // extended bit never Shift's.)
            let message = GuestMessage { hwnd: 1, message: WM_KEYDOWN, wparam: vk, lparam: 1 | u32::from(extended && vk != 0x10) << 24 };
            routed(&mut gui, key, true);
            gui.queue.push_back(message);
            queued(&mut gui, &message, given_side(key, extended), 0);
            assert!(gui.keys[vk as usize] & 0x80 == 0, "not taken yet");
            gui.queue.pop_front();
            taken(&mut gui, &message);
            let (left, right) = (sided(vk, false) as usize, sided(vk, true) as usize);
            let down = |keys: &[u8], at: usize| side_state(keys, at).unwrap_or(keys[at]) & 0x80 != 0;
            let state = [down(&gui.keys, vk as usize), down(&gui.keys, left), down(&gui.keys, right), down(&gui.async_keys, vk as usize), down(&gui.async_keys, left), down(&gui.async_keys, right)];
            assert_eq!(state, expected, "vk {key:#x} extended {extended}");
            assert!(gui.queued_keys.is_empty());
            // Let go the same way: both states are up again.
            let up = GuestMessage { message: WM_KEYUP, lparam: message.lparam | 0xC000_0000, ..message };
            routed(&mut gui, key, false);
            queued(&mut gui, &up, given_side(key, extended), 0);
            taken(&mut gui, &up);
            assert!([vk as usize, left, right].iter().all(|&at| gui.keys[at] & 0x80 == 0 && gui.async_keys[at] & 0x80 == 0), "vk {key:#x}");
        }
        assert_eq!((given_side(0x41, true), given_side(0x10, false), given_side(0x11, true)), (None, Some(0xA0), Some(0xA3)));
        // The keyboard's own keys go by their lParam as before; a side
        // left behind by a message that was never taken is forgotten.
        let mut gui = GuiState::default();
        queued(&mut gui, &key_at(WM_KEYDOWN, 0x11, 0, false), Some(0xA3), 0);
        taken(&mut gui, &key_at(WM_KEYDOWN, 0x11, 0x1D, false));
        assert_eq!((side_state(&gui.keys, 0xA2), side_state(&gui.keys, 0xA3)), (Some(0x81), Some(0)));
        assert!(gui.queued_keys.is_empty());
    }

    /// A key-down taken from the queue is the key press its characters
    /// wait under: TranslateMessage asks for the latest one taken as the
    /// message it has, once; a key-down never asked about is forgotten
    /// with its characters after enough others.
    #[test]
    fn a_key_down_taken_is_the_press_its_characters_wait_under() {
        use crate::win32::PendingChar;
        let mut gui = GuiState::default();
        let down = |vk: u32| GuestMessage { hwnd: 1, message: WM_KEYDOWN, wparam: vk, lparam: 1 };
        // Two keys with the same lParam (typed without a scan code), a
        // key-up between: queued, then taken in turn.
        for (press, vk) in [(1, 0x4A), (2, 0x4B)] {
            let message = down(vk);
            gui.queue.push_back(message);
            queued(&mut gui, &message, None, press);
            gui.pending_chars.push_back(PendingChar { msg: GuestMessage { message: 0x102, ..message }, key: press });
        }
        queued(&mut gui, &key(WM_KEYUP, 0x4A), None, 0);
        assert_eq!(gui.queued_keys.len(), 2, "a key-up with nothing to say is not kept");
        assert_eq!(translated(&mut gui, 1, Some(1)), None, "none taken yet");
        let first = gui.queue.pop_front().unwrap();
        taken(&mut gui, &first);
        assert_eq!(translated(&mut gui, 1, Some(1)), Some(1));
        assert_eq!(translated(&mut gui, 1, Some(1)), None, "asked about once");
        let second = gui.queue.pop_front().unwrap();
        taken(&mut gui, &second);
        assert!(gui.queued_keys.is_empty());
        assert_eq!((translated(&mut gui, 2, None), translated(&mut gui, 1, Some(2))), (None, None), "another window's, another lParam");
        assert_eq!(translated(&mut gui, 1, None), Some(2));
        // Never asked about: forgotten, with its characters, once
        // TAKEN_PRESSES key-downs were taken after it.
        assert_eq!(gui.pending_chars.len(), 2);
        for press in 3..=3 + TAKEN_PRESSES as u32 {
            let message = down(0x41);
            gui.queue.push_back(message);
            queued(&mut gui, &message, None, press);
            if press == 3 {
                gui.pending_chars.push_back(PendingChar { msg: GuestMessage { message: 0x102, ..message }, key: press });
            }
            gui.queue.pop_front();
            taken(&mut gui, &message);
        }
        assert_eq!(gui.taken_presses.len(), TAKEN_PRESSES);
        assert_eq!(gui.pending_chars.iter().map(|c| c.key).collect::<Vec<_>>(), [1, 2], "press 3's went with it");
    }
}
