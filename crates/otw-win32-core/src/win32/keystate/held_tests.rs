#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

/// Forgets the test's keyboard when it ends, however it ends.
struct Keyboard;

impl Drop for Keyboard {
    fn drop(&mut self) {
        forget();
    }
}

fn keyboard() -> Keyboard {
    forget();
    Keyboard
}

#[test]
fn the_keyboard_is_unknown_until_told_and_keeps_each_sides_key() {
    let _keyboard = keyboard();
    assert_eq!(now(), None);
    pressed(0xA5, true);
    let held = now().unwrap();
    assert_eq!((held.keys[0x12] & 0x80, held.keys[0xA5] & 0x80, held.keys[0xA4] & 0x80), (0x80, 0x80, 0));
    pressed(0xA4, true);
    pressed(0xA5, false);
    let held = now().unwrap();
    assert_eq!((held.keys[0x12] & 0x80, held.keys[0xA5] & 0x80, held.keys[0xA4] & 0x80), (0x80, 0, 0x80), "the left Alt still held");
    pressed(0xA4, false);
    assert_eq!(now().unwrap().keys[0x12] & 0x80, 0);
}

/// keys2058.c round 2077 (Windows Server 2025 and 2022): Alt's release is
/// a system key's (WM_SYSKEYUP) only with no other key down since Alt
/// went down; a key held before it (Shift) does not count, Ctrl or a
/// letter or F4 pressed under it does.
#[test]
fn alt_is_with_a_key_when_another_went_down_after_it() {
    let with = |keys: &[(u32, bool)]| {
        let mut held = Held::new();
        for &(vk, down) in keys {
            held.key(vk, down);
        }
        held.alt_with_key
    };
    assert!(!with(&[(0xA4, true)]), "Alt alone");
    assert!(!with(&[(0xA0, true), (0xA4, true)]), "Shift, then Alt");
    assert!(!with(&[(0xA4, true), (0xA4, true), (0xA4, true)]), "Alt repeating");
    assert!(with(&[(0xA4, true), (0x73, true)]), "Alt+F4");
    assert!(with(&[(0xA4, true), (0xA2, true)]), "Alt, Ctrl");
    assert!(with(&[(0xA4, true), (0x58, true), (0x58, false)]), "Alt+X");
    // Alt down again afresh.
    assert!(!with(&[(0xA4, true), (0x58, true), (0xA4, false), (0xA4, true)]));
    // A key let go under Alt is none pressed.
    assert!(!with(&[(0x58, true), (0xA4, true), (0x58, false)]));
}

#[test]
fn taking_the_keyboards_keys_keeps_the_toggles_and_the_mouse_buttons() {
    let mut gui = GuiState::default();
    // The program's: Ctrl and Shift down, Caps Lock toggled, the left
    // button down.
    for vk in [0x11, 0xA2, 0x10, 0xA0] {
        gui.keys[vk] = 0x81;
        gui.async_keys[vk] = 0x81;
    }
    gui.keys[0x14] = 0x01;
    gui.keys[0x01] = 0x80;
    gui.async_keys[0x01] = 0x80;
    let mut held = Held::new();
    held.key(0xA4, true);
    held.key(0x73, true);
    take(&mut gui, &held);
    for keys in [&gui.keys, &gui.async_keys] {
        assert_eq!((keys[0x11], keys[0xA2], keys[0x10], keys[0xA0]), (0x01, 0x01, 0x01, 0x01), "Ctrl and Shift up, still toggled");
        assert_eq!((keys[0x12], keys[0xA4], keys[0x73]), (0x80, 0x80, 0x80), "Alt and F4 held");
        assert_eq!(keys[0x01], 0x80, "the button");
    }
    assert_eq!(gui.keys[0x14], 0x01);
    assert!(gui.alt_with_key);
}

#[test]
fn a_process_takes_the_keyboards_keys_once_per_change_of_foreground() {
    let _keyboard = keyboard();
    let mut gui = GuiState::default();
    // Nothing told of the keyboard: the process keeps its own.
    gui.keys[0x11] = 0x80;
    assert!(!foreground_taken(&mut gui, 1));
    assert_eq!((gui.keys[0x11], gui.keyboard_generation), (0x80, 1));
    pressed(0xA4, true);
    // The same foreground: nothing changes.
    assert!(!foreground_taken(&mut gui, 1));
    assert_eq!(gui.keys[0x12], 0);
    // Taken back after another had it.
    assert!(foreground_taken(&mut gui, 3));
    assert_eq!((gui.keys[0x11], gui.keys[0x12], gui.async_keys[0x12]), (0, 0x80, 0x80));
    gui.keys[0x12] = 0;
    assert!(!foreground_taken(&mut gui, 3));
    assert_eq!(gui.keys[0x12], 0);
}
