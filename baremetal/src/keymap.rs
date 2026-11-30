//! Keys, as the desktop takes them from any keyboard (PS/2 bytes, or USB
//! keys made into the same set 1 scan codes): the modifiers and lock keys
//! held, and what a key is for Windows programs (a virtual key, a
//! character) and for the shell. Caps Lock makes letters capitals (Shift
//! turns them back), Num Lock makes the keypad digits (Shift turns it
//! back to the navigation keys), as on Windows. Pure, tested on the host
//! (tests/baremetal_input.rs).

use otw_vm::shell::{Key, Mods};

pub const VK_CAPITAL: u32 = 0x14;
pub const VK_NUMLOCK: u32 = 0x90;
pub const VK_SCROLL: u32 = 0x91;

const CAPS_LOCK: u8 = 0x3A;
const NUM_LOCK: u8 = 0x45;
const SCROLL_LOCK: u8 = 0x46;

/// The lock keys' states (one for the whole session: every keyboard's
/// lights show it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Locks {
    pub caps: bool,
    pub num: bool,
    pub scroll: bool,
}

impl Locks {
    /// A USB keyboard's output report: Num 1, Caps 2, Scroll 4.
    pub fn usb_lights(&self) -> u8 {
        self.num as u8 | (self.caps as u8) << 1 | (self.scroll as u8) << 2
    }

    /// A PS/2 keyboard's lights (command 0xED): Scroll 1, Num 2, Caps 4.
    pub fn ps2_lights(&self) -> u8 {
        self.scroll as u8 | (self.num as u8) << 1 | (self.caps as u8) << 2
    }
}

/// The keyboard as the desktop follows it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Keyboard {
    pub mods: Mods,
    pub locks: Locks,
    /// The lock keys held (a key held repeats its make code: one toggle).
    held: [bool; 3],
}

impl Keyboard {
    /// A key went down or up (`scan` without the release bit). Whether a
    /// lock changed.
    pub fn key(&mut self, scan: u8, extended: bool, released: bool) -> bool {
        match (scan, extended) {
            // (E0 2A, E0 36: the shifts a PS/2 keyboard pretends around its
            // grey keys; not the user's.)
            (0x2A | 0x36, false) => self.mods.shift = !released,
            (0x1D, _) => self.mods.ctrl = !released,
            (0x38, _) => self.mods.alt = !released,
            (CAPS_LOCK | NUM_LOCK | SCROLL_LOCK, false) => {
                let index = match scan {
                    CAPS_LOCK => 0,
                    NUM_LOCK => 1,
                    _ => 2,
                };
                let was_held = core::mem::replace(&mut self.held[index], !released);
                if !released && !was_held {
                    match scan {
                        CAPS_LOCK => self.locks.caps = !self.locks.caps,
                        NUM_LOCK => self.locks.num = !self.locks.num,
                        _ => self.locks.scroll = !self.locks.scroll,
                    }
                    return true;
                }
            }
            _ => {}
        }
        false
    }

    /// The keypad's keys are digits now (Num Lock on, Shift not held).
    fn keypad_digits(&self) -> bool {
        self.locks.num && !self.mods.shift
    }

    /// The Windows virtual key of a key.
    pub fn virtual_key(&self, scan: u8, extended: bool) -> Option<u32> {
        if extended {
            return Some(match scan {
                0x48 => 0x26,
                0x50 => 0x28,
                0x4B => 0x25,
                0x4D => 0x27,
                0x47 => 0x24,
                0x4F => 0x23,
                0x49 => 0x21,
                0x51 => 0x22,
                0x52 => 0x2D,
                0x53 => 0x2E,
                0x1C => 0x0D,
                0x1D => 0x11,
                0x38 => 0x12,
                0x35 => 0x6F, // keypad /
                0x37 => 0x2C, // Print Screen
                0x5B | 0x5C => 0x5B,
                0x5D => 0x5D,
                _ => return None,
            });
        }
        if let Some(index) = keypad_index(scan) {
            return Some(if self.keypad_digits() {
                [0x67, 0x68, 0x69, 0x64, 0x65, 0x66, 0x61, 0x62, 0x63, 0x60, 0x6E][index]
            } else {
                [0x24, 0x26, 0x21, 0x25, 0x0C, 0x27, 0x23, 0x28, 0x22, 0x2D, 0x2E][index]
            });
        }
        const LETTERS: &[(u8, &str)] = &[(0x10, "QWERTYUIOP"), (0x1E, "ASDFGHJKL"), (0x2C, "ZXCVBNM")];
        for (first, row) in LETTERS {
            let index = scan.wrapping_sub(*first) as usize;
            if index < row.len() {
                return Some(row.as_bytes()[index] as u32);
            }
        }
        Some(match scan {
            0x02..=0x0A => 0x31 + (scan - 0x02) as u32,
            0x0B => 0x30,
            0x01 => 0x1B,
            0x0E => 0x08,
            0x0F => 0x09,
            0x1C => 0x0D,
            0x39 => 0x20,
            0x2A | 0x36 => 0x10,
            0x1D => 0x11,
            0x38 => 0x12,
            0x3B..=0x44 => 0x70 + (scan - 0x3B) as u32,
            0x57 => 0x7A,
            0x58 => 0x7B,
            0x0C => 0xBD,
            0x0D => 0xBB,
            0x1A => 0xDB,
            0x1B => 0xDD,
            0x27 => 0xBA,
            0x28 => 0xDE,
            0x29 => 0xC0,
            0x2B => 0xDC,
            0x33 => 0xBC,
            0x34 => 0xBE,
            0x35 => 0xBF,
            0x37 => 0x6A, // keypad *
            0x4A => 0x6D, // keypad -
            0x4E => 0x6B, // keypad +
            0x56 => 0xE2, // the key between left Shift and Z
            CAPS_LOCK => VK_CAPITAL,
            NUM_LOCK => VK_NUMLOCK,
            SCROLL_LOCK => VK_SCROLL,
            _ => return None,
        })
    }

    /// The shell's key for a key.
    pub fn shell_key(&self, scan: u8, extended: bool) -> Option<Key> {
        // The keypad without Num Lock: the navigation keys.
        let (scan, extended) = match keypad_index(scan) {
            Some(_) if !extended && !self.keypad_digits() => (scan, true),
            _ => (scan, extended),
        };
        if extended {
            return Some(match scan {
                0x48 => Key::Up,
                0x50 => Key::Down,
                0x4B => Key::Left,
                0x4D => Key::Right,
                0x47 => Key::Home,
                0x4F => Key::End,
                0x49 => Key::PageUp,
                0x51 => Key::PageDown,
                0x53 => Key::Delete,
                0x1C => Key::Enter,
                0x35 => Key::Char('/'),
                0x5B | 0x5C => Key::Logo,
                0x5D => Key::Apps,
                _ => return None,
            });
        }
        Some(match scan {
            0x01 => Key::Escape,
            0x0E => Key::Backspace,
            0x0F => Key::Tab,
            0x1C => Key::Enter,
            0x3C => Key::F2,
            0x3E => Key::F4,
            0x3F => Key::F5,
            0x44 => Key::F10,
            _ => Key::Char(self.printable(scan)?),
        })
    }

    /// The character a key types (not extended), with the shifts and locks.
    fn printable(&self, scan: u8) -> Option<char> {
        if let Some(index) = keypad_index(scan) {
            return self.keypad_digits().then_some(['7', '8', '9', '4', '5', '6', '1', '2', '3', '0', '.'][index]);
        }
        match scan {
            0x39 => return Some(' '),
            0x37 => return Some('*'),
            0x4A => return Some('-'),
            0x4E => return Some('+'),
            0x2B => return Some(if self.mods.shift { '|' } else { '\\' }),
            _ => {}
        }
        const ROWS: [(u8, &str, &str); 4] = [
            (0x02, "1234567890-=", "!@#$%^&*()_+"),
            (0x10, "qwertyuiop[]", "QWERTYUIOP{}"),
            (0x1E, "asdfghjkl;'`", "ASDFGHJKL:\"~"),
            (0x2C, "zxcvbnm,./", "ZXCVBNM<>?"),
        ];
        for (first, plain, shifted) in ROWS {
            let index = scan.wrapping_sub(first) as usize;
            let Some(c) = plain.chars().nth(index) else { continue };
            // Caps Lock: letters only, and Shift undoes it.
            let shift = if c.is_ascii_lowercase() { self.mods.shift != self.locks.caps } else { self.mods.shift };
            return if shift { shifted.chars().nth(index) } else { Some(c) };
        }
        None
    }

    /// The character (WM_CHAR) a key going down gives a program.
    pub fn character(&self, scan: u8, extended: bool) -> Option<u32> {
        let ch = match self.shell_key(scan, extended)? {
            Key::Char(c) => c as u32,
            Key::Enter => 0x0D,
            Key::Backspace => 0x08,
            Key::Tab => 0x09,
            Key::Escape => 0x1B,
            _ => return None,
        };
        // Ctrl and a letter: the control character.
        match self.virtual_key(scan, extended) {
            Some(vk) if self.mods.ctrl && (0x41..=0x5A).contains(&vk) => Some(vk - 0x40),
            _ => Some(ch),
        }
    }
}

/// The keypad's 7 8 9 / 4 5 6 / 1 2 3 / 0 . keys (not extended), in that
/// order.
fn keypad_index(scan: u8) -> Option<usize> {
    [0x47, 0x48, 0x49, 0x4B, 0x4C, 0x4D, 0x4F, 0x50, 0x51, 0x52, 0x53].iter().position(|&s| s == scan)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(keyboard: &mut Keyboard, scan: u8) -> bool {
        let changed = keyboard.key(scan, false, false);
        keyboard.key(scan, false, true);
        changed
    }

    #[test]
    fn caps_lock_capitalises_letters_and_shift_undoes_it() {
        let mut k = Keyboard::default();
        let a = 0x1E;
        assert_eq!(k.character(a, false), Some('a' as u32));
        assert!(press(&mut k, CAPS_LOCK));
        assert!(k.locks.caps);
        assert_eq!(k.character(a, false), Some('A' as u32));
        assert_eq!(k.shell_key(a, false), Some(Key::Char('A')));
        // Not digits or punctuation.
        assert_eq!(k.character(0x02, false), Some('1' as u32));
        assert_eq!(k.character(0x27, false), Some(';' as u32));
        // Shift with Caps Lock: lower case; other keys shifted as ever.
        k.key(0x2A, false, false);
        assert_eq!(k.character(a, false), Some('a' as u32));
        assert_eq!(k.character(0x02, false), Some('!' as u32));
        k.key(0x2A, false, true);
        // The virtual key is the same either way.
        assert_eq!(k.virtual_key(a, false), Some(0x41));
        assert!(press(&mut k, CAPS_LOCK));
        assert_eq!(k.character(a, false), Some('a' as u32));
    }

    #[test]
    fn a_held_lock_key_toggles_once() {
        let mut k = Keyboard::default();
        // PS/2 repeats the make code while a key is held.
        assert!(k.key(CAPS_LOCK, false, false));
        assert!(!k.key(CAPS_LOCK, false, false));
        assert!(!k.key(CAPS_LOCK, false, false));
        assert!(!k.key(CAPS_LOCK, false, true));
        assert!(k.locks.caps);
        assert!(press(&mut k, SCROLL_LOCK));
        assert!(press(&mut k, NUM_LOCK));
        assert_eq!(k.locks, Locks { caps: true, num: true, scroll: true });
        assert_eq!((k.locks.usb_lights(), k.locks.ps2_lights()), (7, 7));
        assert!(press(&mut k, CAPS_LOCK));
        assert_eq!((k.locks.usb_lights(), k.locks.ps2_lights()), (0b101, 0b011));
    }

    #[test]
    fn num_lock_switches_the_keypad() {
        let mut k = Keyboard::default();
        let seven = 0x47;
        // Off: navigation.
        assert_eq!(k.virtual_key(seven, false), Some(0x24));
        assert_eq!(k.shell_key(seven, false), Some(Key::Home));
        assert_eq!(k.character(seven, false), None);
        assert_eq!(k.virtual_key(0x4C, false), Some(0x0C), "5: VK_CLEAR");
        assert!(press(&mut k, NUM_LOCK));
        // On: digits.
        assert_eq!(k.virtual_key(seven, false), Some(0x67));
        assert_eq!(k.character(seven, false), Some('7' as u32));
        assert_eq!(k.character(0x52, false), Some('0' as u32));
        assert_eq!(k.character(0x53, false), Some('.' as u32));
        assert_eq!(k.virtual_key(0x53, false), Some(0x6E));
        // Shift turns it back for the moment.
        k.key(0x36, false, false);
        assert_eq!(k.virtual_key(0x50, false), Some(0x28));
        assert_eq!(k.shell_key(0x50, false), Some(Key::Down));
        k.key(0x36, false, true);
        // The grey keys are never digits.
        assert_eq!(k.virtual_key(0x47, true), Some(0x24));
        // The operators type the same either way.
        assert_eq!(k.character(0x37, false), Some('*' as u32));
        assert_eq!(k.character(0x4E, false), Some('+' as u32));
        assert_eq!(k.character(0x35, true), Some('/' as u32));
        assert_eq!(k.virtual_key(0x4A, false), Some(0x6D));
    }

    #[test]
    fn modifiers_and_their_pretend_shifts() {
        let mut k = Keyboard::default();
        // A PS/2 keyboard's E0 2A around a grey arrow is not Shift.
        k.key(0x2A, true, false);
        assert!(!k.mods.shift);
        k.key(0x1D, true, false);
        assert!(k.mods.ctrl, "right Ctrl");
        assert_eq!(k.character(0x2E, false), Some(3), "Ctrl+C");
        k.key(0x1D, true, true);
        k.key(0x38, false, false);
        assert!(k.mods.alt);
        assert_eq!(k.virtual_key(CAPS_LOCK, false), Some(VK_CAPITAL));
        assert_eq!(k.virtual_key(NUM_LOCK, false), Some(VK_NUMLOCK));
        assert_eq!(k.virtual_key(SCROLL_LOCK, false), Some(VK_SCROLL));
    }

    #[test]
    fn the_keys_the_desktop_always_had() {
        let k = Keyboard::default();
        assert_eq!(k.virtual_key(0x10, false), Some('Q' as u32));
        assert_eq!(k.virtual_key(0x3B, false), Some(0x70));
        assert_eq!(k.virtual_key(0x48, true), Some(0x26));
        assert_eq!(k.shell_key(0x5B, true), Some(Key::Logo));
        assert_eq!(k.shell_key(0x3C, false), Some(Key::F2));
        assert_eq!(k.character(0x1C, false), Some(0x0D));
        assert_eq!(k.character(0x0E, false), Some(0x08));
        assert_eq!(k.character(0x2B, false), Some('\\' as u32));
        assert_eq!(k.character(0x29, false), Some('`' as u32));
        assert_eq!(k.character(0x3B, false), None, "F1 types nothing");
    }
}
