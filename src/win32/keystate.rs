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

/// A key event became a message: the physical state follows it.
pub fn routed(gui: &mut GuiState, vk: u32, down: bool) {
    change(&mut gui.async_keys, vk, down);
}

/// A mouse button went down or up (its message's place in the queue does
/// not change what GetKeyState says of it), or a modal loop took a key
/// from the input (no message comes of it): both states follow at once.
pub fn at_once(gui: &mut GuiState, vk: u32, down: bool) {
    for keys in [&mut gui.keys, &mut gui.async_keys] {
        if let Some(state) = keys.get_mut(vk as usize & 0xFF) {
            if down {
                *state |= 0x80;
            } else {
                *state &= !0x80;
            }
        }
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
    change(&mut gui.keys, message.wparam, down);
}

/// Down (bit 0x80; each press toggles bit 0x01) or up.
fn change(keys: &mut [u8], vk: u32, down: bool) {
    let Some(state) = keys.get_mut(vk as usize & 0xFF) else {
        return;
    };
    if down {
        // A key held down repeats: it toggles once, when it goes down.
        if *state & 0x80 == 0 {
            *state ^= 0x01;
        }
        *state |= 0x80;
    } else {
        *state &= !0x80;
    }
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
}
