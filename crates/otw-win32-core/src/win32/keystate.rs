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
//! messages are taken from the queue (`taken`).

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

/// A mouse button went down or up (its message's place in the queue does
/// not change what GetKeyState says of it), or a modal loop took a key
/// from the input (no message comes of it): both states follow at once.
pub fn at_once(gui: &mut GuiState, vk: u32, down: bool) {
    for keys in [&mut gui.keys, &mut gui.async_keys] {
        change(keys, vk, down, false);
    }
}

/// A message was taken from the queue: a key message changes the state
/// GetKeyState gives.
pub fn taken(gui: &mut GuiState, message: &GuestMessage) {
    let down = match message.message {
        WM_KEYDOWN | WM_SYSKEYDOWN => true,
        WM_KEYUP | WM_SYSKEYUP => false,
        _ => return,
    };
    change(&mut gui.keys, message_key(message), down, true);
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
    fn mouse_buttons_change_both_at_once() {
        let mut gui = GuiState::default();
        at_once(&mut gui, 0x01, true);
        assert_eq!((gui.keys[0x01], gui.async_keys[0x01]), (0x80, 0x80));
        at_once(&mut gui, 0x01, false);
        assert_eq!((gui.keys[0x01], gui.async_keys[0x01]), (0, 0));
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
}
