//! The test bridge's keys (#1787): key names and text as the scan codes
//! (set 1, an extended key's E0 prefix its own byte) a keyboard sends, so
//! that what the developer sends enters where a real keyboard's keys do
//! and the desktop takes it as theirs. The codes are a US keyboard's:
//! the layout the machine has chosen turns them into characters.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

/// A key: its scan code and whether it is an extended one (E0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub code: u8,
    pub extended: bool,
}

const fn plain(code: u8) -> Key {
    Key { code, extended: false }
}

const fn extended(code: u8) -> Key {
    Key { code, extended: true }
}

const SHIFT: Key = plain(0x2A);

/// The key a name stands for: a letter or digit, or a named key.
pub fn named(name: &str) -> Option<Key> {
    let lower = name.to_ascii_lowercase();
    if lower.len() == 1 {
        let c = lower.as_bytes()[0] as char;
        if let Some((key, false)) = of_char(c) {
            return Some(key);
        }
    }
    if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
        return match n {
            1..=10 => Some(plain(0x3A + n)),
            11 => Some(plain(0x57)),
            12 => Some(plain(0x58)),
            _ => None,
        };
    }
    Some(match lower.as_str() {
        "esc" | "escape" => plain(0x01),
        "backspace" | "bksp" => plain(0x0E),
        "tab" => plain(0x0F),
        "enter" | "return" => plain(0x1C),
        "ctrl" | "control" | "lctrl" => plain(0x1D),
        "rctrl" => extended(0x1D),
        "shift" | "lshift" => SHIFT,
        "rshift" => plain(0x36),
        "alt" | "lalt" => plain(0x38),
        "ralt" | "altgr" => extended(0x38),
        "space" => plain(0x39),
        "capslock" | "caps" => plain(0x3A),
        "numlock" => plain(0x45),
        "scrolllock" => plain(0x46),
        "home" => extended(0x47),
        "up" => extended(0x48),
        "pgup" | "pageup" => extended(0x49),
        "left" => extended(0x4B),
        "right" => extended(0x4D),
        "end" => extended(0x4F),
        "down" => extended(0x50),
        "pgdn" | "pagedown" => extended(0x51),
        "ins" | "insert" => extended(0x52),
        "del" | "delete" => extended(0x53),
        "win" | "lwin" | "super" => extended(0x5B),
        "rwin" => extended(0x5C),
        "menu" | "apps" => extended(0x5D),
        _ => return None,
    })
}

/// The key that types `c` on a US keyboard, and whether with Shift.
pub fn of_char(c: char) -> Option<(Key, bool)> {
    const ROW_Q: &[u8] = b"qwertyuiop";
    const ROW_A: &[u8] = b"asdfghjkl";
    const ROW_Z: &[u8] = b"zxcvbnm";
    if c.is_ascii_uppercase() {
        return of_char(c.to_ascii_lowercase()).map(|(key, _)| (key, true));
    }
    let b = u8::try_from(c).ok()?;
    let index = |row: &[u8]| row.iter().position(|&r| r == b).map(|i| i as u8);
    if let Some(i) = index(ROW_Q) {
        return Some((plain(0x10 + i), false));
    }
    if let Some(i) = index(ROW_A) {
        return Some((plain(0x1E + i), false));
    }
    if let Some(i) = index(ROW_Z) {
        return Some((plain(0x2C + i), false));
    }
    let (code, shift) = match b {
        b'1'..=b'9' => (0x02 + (b - b'1'), false),
        b'0' => (0x0B, false),
        b'!' => (0x02, true),
        b'@' => (0x03, true),
        b'#' => (0x04, true),
        b'$' => (0x05, true),
        b'%' => (0x06, true),
        b'^' => (0x07, true),
        b'&' => (0x08, true),
        b'*' => (0x09, true),
        b'(' => (0x0A, true),
        b')' => (0x0B, true),
        b'-' => (0x0C, false),
        b'_' => (0x0C, true),
        b'=' => (0x0D, false),
        b'+' => (0x0D, true),
        b'[' => (0x1A, false),
        b'{' => (0x1A, true),
        b']' => (0x1B, false),
        b'}' => (0x1B, true),
        b';' => (0x27, false),
        b':' => (0x27, true),
        b'\'' => (0x28, false),
        b'"' => (0x28, true),
        b'`' => (0x29, false),
        b'~' => (0x29, true),
        b'\\' => (0x2B, false),
        b'|' => (0x2B, true),
        b',' => (0x33, false),
        b'<' => (0x33, true),
        b'.' => (0x34, false),
        b'>' => (0x34, true),
        b'/' => (0x35, false),
        b'?' => (0x35, true),
        b' ' => (0x39, false),
        b'\t' => (0x0F, false),
        b'\n' => (0x1C, false),
        _ => return None,
    };
    Some((plain(code), shift))
}

fn press(key: Key, out: &mut Vec<u8>) {
    if key.extended {
        out.push(0xE0);
    }
    out.push(key.code);
}

fn release(key: Key, out: &mut Vec<u8>) {
    if key.extended {
        out.push(0xE0);
    }
    out.push(key.code | 0x80);
}

/// The most keys one request presses.
pub const MAX_KEYS: usize = 4096;

/// Key names, space-separated, each a key or a chord (`ctrl+alt+del`,
/// `shift+tab`: the first ones held while the last is pressed): each
/// key's scan codes, pressed and released, one group a name.
pub fn key_names(text: &str) -> Result<Vec<Vec<u8>>, String> {
    let mut groups = Vec::new();
    for word in text.split_whitespace() {
        if groups.len() >= MAX_KEYS {
            return Err(format!("more than {MAX_KEYS} keys"));
        }
        let keys: Option<Vec<Key>> = word.split('+').map(named).collect();
        let keys = match keys {
            Some(keys) if !keys.is_empty() => keys,
            _ => return Err(format!("no key is named '{word}'")),
        };
        let mut out = Vec::new();
        for &key in &keys {
            press(key, &mut out);
        }
        for &key in keys.iter().rev() {
            release(key, &mut out);
        }
        groups.push(out);
    }
    Ok(groups)
}

/// Text as the keys that type it (Shift held for capitals and symbols;
/// a new line is Enter; `\r` is left out): one group a character. A
/// character a US keyboard has no key for is refused, naming it.
pub fn text_keys(text: &str) -> Result<Vec<Vec<u8>>, String> {
    let mut groups = Vec::new();
    for c in text.chars().filter(|&c| c != '\r') {
        if groups.len() >= MAX_KEYS {
            return Err(format!("more than {MAX_KEYS} characters"));
        }
        let Some((key, shift)) = of_char(c) else {
            return Err(format!("no key types {c:?} (U+{:04X}): only what a US keyboard types", c as u32));
        };
        let mut out = vec![];
        if shift {
            press(SHIFT, &mut out);
        }
        press(key, &mut out);
        release(key, &mut out);
        if shift {
            release(SHIFT, &mut out);
        }
        groups.push(out);
    }
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_digits_and_symbols_are_the_keys_of_a_us_keyboard() {
        assert_eq!(of_char('a'), Some((plain(0x1E), false)));
        assert_eq!(of_char('Q'), Some((plain(0x10), true)));
        assert_eq!(of_char('m'), Some((plain(0x32), false)));
        assert_eq!(of_char('1'), Some((plain(0x02), false)));
        assert_eq!(of_char('0'), Some((plain(0x0B), false)));
        assert_eq!(of_char('\\'), Some((plain(0x2B), false)));
        assert_eq!(of_char(':'), Some((plain(0x27), true)));
        assert_eq!(of_char('?'), Some((plain(0x35), true)));
        assert_eq!(of_char('ą'), None);
    }

    #[test]
    fn text_is_typed_with_shift_where_it_needs_it() {
        let groups = text_keys("Hi!\r\n").unwrap();
        assert_eq!(groups, vec![vec![0x2A, 0x23, 0xA3, 0xAA], vec![0x17, 0x97], vec![0x2A, 0x02, 0x82, 0xAA], vec![0x1C, 0x9C]]);
        let err = text_keys("zażółć").unwrap_err();
        assert!(err.contains("U+017C"), "{err}");
        assert_eq!(text_keys(&"a".repeat(MAX_KEYS)).unwrap().len(), MAX_KEYS);
        assert!(text_keys(&"a".repeat(MAX_KEYS + 1)).is_err());
    }

    #[test]
    fn named_keys_and_chords() {
        assert_eq!(key_names("enter").unwrap(), vec![vec![0x1C, 0x9C]]);
        assert_eq!(key_names("Up").unwrap(), vec![vec![0xE0, 0x48, 0xE0, 0xC8]]);
        assert_eq!(key_names("f1 F12").unwrap(), vec![vec![0x3B, 0xBB], vec![0x58, 0xD8]]);
        assert_eq!(
            key_names("ctrl+alt+del").unwrap(),
            vec![vec![0x1D, 0x38, 0xE0, 0x53, 0xE0, 0xD3, 0xB8, 0x9D]]
        );
        assert_eq!(key_names("win+r").unwrap(), vec![vec![0xE0, 0x5B, 0x13, 0x93, 0xE0, 0xDB]]);
        assert_eq!(key_names("alt+space x").unwrap().len(), 2);
        assert!(key_names("ctrl+").is_err());
        assert!(key_names("hyper").is_err());
        assert!(key_names("f13").is_err());
        assert_eq!(key_names("  ").unwrap(), Vec::<Vec<u8>>::new());
    }
}
