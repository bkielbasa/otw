//! Keyboard layouts (#505, #22): which character each key of the main
//! block types, with Shift, AltGr and Caps Lock, and which virtual key it
//! is, for the layouts OTW knows; and the session's layouts (those the
//! user has, and the one new programs start with).
//!
//! A layout is named as Windows names it: its KLID ("00000415", the
//! registry's `Keyboard Layout\Preload` values and `LoadKeyboardLayout`'s
//! argument) and its HKL (`0x04150415`: the language in the low word, the
//! layout in the high one), what `GetKeyboardLayout` and
//! `WM_INPUTLANGCHANGE` carry.
//!
//! Keys are set 1 scan codes, as the desktop has them. The tables cover
//! the main block (the digits row, the three letter rows, the key left of
//! 1, the one by Enter, the one between left Shift and Z, Space); the rest
//! (arrows, the keypad, function keys) is the same in every layout.
//!
//! Pure: tables and functions of them, tested here. The session state at
//! the end is a few atomics (the kernel and every program share it).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

/// A row of keys: its first scan code, what each types alone and with
/// Shift.
type Row = (u8, &'static str, &'static str);

/// A layout.
#[derive(Debug, PartialEq, Eq)]
pub struct Layout {
    /// The KLID, as a number (`0x00000415`).
    pub klid: u32,
    /// What the notification area shows: the language, three letters.
    pub short: &'static str,
    /// Told apart from another layout of the same language (`US`, `UK`).
    pub tag: &'static str,
    /// Windows' name of the layout ("Polish (Programmers)").
    pub name: &'static str,
    /// The language ("Polish", "English (United States)").
    pub language: &'static str,
    /// The character set `WM_INPUTLANGCHANGE` carries (ANSI_CHARSET 0,
    /// EASTEUROPE_CHARSET 238).
    pub charset: u32,
    /// The right Alt key is AltGr (Windows' KLLF_ALTGR): programs see it
    /// as Ctrl+Alt, and it types the third level.
    pub altgr: bool,
    rows: &'static [Row],
    /// AltGr's characters: (scan, alone, with Shift); '\0' for none.
    third: &'static [(u8, char, char)],
    /// Dead keys: (scan, with Shift, with AltGr). The character in the
    /// table at that place is the accent's spacing form.
    dead: &'static [(u8, bool, bool)],
    /// Caps Lock works as Shift on the digits row (French AZERTY).
    caps_digits: bool,
    /// The virtual keys of its OEM keys (the punctuation and accented
    /// letters) where they are not US's at the same place, as Windows'
    /// layout has them: (scan, VK).
    oem: &'static [(u8, u32)],
}

/// What a key types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typed {
    Char(char),
    /// A dead key: the accent (its spacing form) waits for the next key.
    Dead(char),
}

impl Typed {
    pub fn char(self) -> char {
        match self {
            Self::Char(c) | Self::Dead(c) => c,
        }
    }
}

/// The modifiers that choose a key's character.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Level {
    pub shift: bool,
    /// AltGr, or Ctrl+Alt (Windows takes either for it).
    pub altgr: bool,
    pub caps: bool,
}

const US_ROWS: &[Row] = &[
    (0x02, "1234567890-=", "!@#$%^&*()_+"),
    (0x10, "qwertyuiop[]", "QWERTYUIOP{}"),
    (0x1E, "asdfghjkl;'`", "ASDFGHJKL:\"~"),
    (0x2B, "\\zxcvbnm,./", "|ZXCVBNM<>?"),
    (0x39, " ", " "),
    (0x56, "\\", "|"),
];

pub const US: Layout = Layout {
    klid: 0x0000_0409,
    short: "ENG",
    tag: "US",
    name: "US",
    language: "English (United States)",
    charset: 0,
    altgr: false,
    rows: US_ROWS,
    third: &[],
    dead: &[],
    caps_digits: false,
    oem: &[],
};

pub const UK: Layout = Layout {
    klid: 0x0000_0809,
    short: "ENG",
    tag: "UK",
    name: "United Kingdom",
    language: "English (United Kingdom)",
    charset: 0,
    altgr: true,
    rows: &[
        (0x02, "1234567890-=", "!\"£$%^&*()_+"),
        (0x10, "qwertyuiop[]", "QWERTYUIOP{}"),
        (0x1E, "asdfghjkl;'`", "ASDFGHJKL:@¬"),
        (0x2B, "#zxcvbnm,./", "~ZXCVBNM<>?"),
        (0x39, " ", " "),
        (0x56, "\\", "|"),
    ],
    third: &[(0x05, '€', '\0'), (0x29, '¦', '\0'), (0x1E, 'á', 'Á'), (0x12, 'é', 'É'), (0x17, 'í', 'Í'), (0x18, 'ó', 'Ó'), (0x16, 'ú', 'Ú')],
    dead: &[],
    caps_digits: false,
    oem: &[(0x28, 0xC0), (0x29, 0xDF), (0x2B, 0xDE)],
};

pub const GERMAN: Layout = Layout {
    klid: 0x0000_0407,
    short: "DEU",
    tag: "DE",
    name: "German",
    language: "German (Germany)",
    charset: 0,
    altgr: true,
    rows: &[
        (0x02, "1234567890ß´", "!\"§$%&/()=?`"),
        (0x10, "qwertzuiopü+", "QWERTZUIOPÜ*"),
        (0x1E, "asdfghjklöä^", "ASDFGHJKLÖÄ°"),
        (0x2B, "#yxcvbnm,.-", "'YXCVBNM;:_"),
        (0x39, " ", " "),
        (0x56, "<", ">"),
    ],
    third: &[
        (0x03, '²', '\0'),
        (0x04, '³', '\0'),
        (0x08, '{', '\0'),
        (0x09, '[', '\0'),
        (0x0A, ']', '\0'),
        (0x0B, '}', '\0'),
        (0x0C, '\\', '\0'),
        (0x10, '@', '\0'),
        (0x12, '€', '\0'),
        (0x1B, '~', '\0'),
        (0x32, 'µ', '\0'),
        (0x56, '|', '\0'),
    ],
    // ´ and ` (the key left of Backspace), ^ (left of 1).
    dead: &[(0x0D, false, false), (0x0D, true, false), (0x29, false, false)],
    caps_digits: false,
    // ß ´ ü + ö ä ^ # -
    oem: &[(0x0C, 0xDB), (0x0D, 0xDD), (0x1A, 0xBA), (0x1B, 0xBB), (0x27, 0xC0), (0x28, 0xDE), (0x29, 0xDC), (0x2B, 0xBF), (0x35, 0xBD)],
};

pub const FRENCH: Layout = Layout {
    klid: 0x0000_040C,
    short: "FRA",
    tag: "FR",
    name: "French",
    language: "French (France)",
    charset: 0,
    altgr: true,
    rows: &[
        (0x02, "&é\"'(-è_çà)=", "1234567890°+"),
        (0x10, "azertyuiop^$", "AZERTYUIOP¨£"),
        (0x1E, "qsdfghjklmù²", "QSDFGHJKLM%\0"),
        (0x2B, "*wxcvbn,;:!", "µWXCVBN?./§"),
        (0x39, " ", " "),
        (0x56, "<", ">"),
    ],
    third: &[
        (0x03, '~', '\0'),
        (0x04, '#', '\0'),
        (0x05, '{', '\0'),
        (0x06, '[', '\0'),
        (0x07, '|', '\0'),
        (0x08, '`', '\0'),
        (0x09, '\\', '\0'),
        (0x0A, '^', '\0'),
        (0x0B, '@', '\0'),
        (0x0C, ']', '\0'),
        (0x0D, '}', '\0'),
        (0x12, '€', '\0'),
        (0x1B, '¤', '\0'),
    ],
    // ^ and ¨ (right of P); ~ and ` with AltGr (2 and 7).
    dead: &[(0x1A, false, false), (0x1A, true, false), (0x03, false, true), (0x08, false, true)],
    caps_digits: true,
    // ) = ^ $ ù ² * , ; : !
    oem: &[(0x0C, 0xDB), (0x0D, 0xBB), (0x1A, 0xDD), (0x1B, 0xBA), (0x28, 0xC0), (0x29, 0xDE), (0x2B, 0xDC), (0x32, 0xBC), (0x33, 0xBE), (0x34, 0xBF), (0x35, 0xDF)],
};

pub const POLISH: Layout = Layout {
    klid: 0x0000_0415,
    short: "POL",
    tag: "PL",
    name: "Polish (Programmers)",
    language: "Polish",
    charset: 238,
    altgr: true,
    rows: US_ROWS,
    third: &[
        (0x1E, 'ą', 'Ą'),
        (0x2E, 'ć', 'Ć'),
        (0x12, 'ę', 'Ę'),
        (0x26, 'ł', 'Ł'),
        (0x31, 'ń', 'Ń'),
        (0x18, 'ó', 'Ó'),
        (0x1F, 'ś', 'Ś'),
        (0x2D, 'ź', 'Ź'),
        (0x2C, 'ż', 'Ż'),
        (0x16, '€', '\0'),
    ],
    dead: &[],
    caps_digits: false,
    oem: &[],
};

/// Every layout OTW has, in the order Settings lists them.
pub const LAYOUTS: &[&Layout] = &[&US, &UK, &GERMAN, &FRENCH, &POLISH];

/// The HKL of US English, what a session without a choice has.
pub const HKL_US: u32 = 0x0409_0409;

/// The HKL of a KLID (`0x00000415` → `0x04150415`): the language in both
/// words, as Windows makes it for a layout that is its language's first.
pub fn hkl_of_klid(klid: u32) -> u32 {
    let language = klid & 0xFFFF;
    language << 16 | language
}

/// The layout of a KLID.
pub fn by_klid(klid: u32) -> Option<&'static Layout> {
    LAYOUTS.iter().copied().find(|l| l.klid == klid)
}

/// The layout of an HKL (its language's, when the high word is another
/// layout of it).
pub fn by_hkl(hkl: u32) -> Option<&'static Layout> {
    LAYOUTS.iter().copied().find(|l| l.hkl() == hkl).or_else(|| LAYOUTS.iter().copied().find(|l| l.klid & 0xFFFF == hkl & 0xFFFF))
}

/// The layout of an HKL, US for one OTW does not have.
pub fn of(hkl: u32) -> &'static Layout {
    by_hkl(hkl).unwrap_or(&US)
}

/// A KLID as the registry writes it ("00000415").
pub fn klid_text(klid: u32) -> String {
    format!("{klid:08X}")
}

/// A KLID from its text ("00000415", any case).
pub fn parse_klid(text: &str) -> Option<u32> {
    let text = text.trim().trim_end_matches('\0');
    if text.is_empty() || text.len() > 8 {
        return None;
    }
    u32::from_str_radix(text, 16).ok()
}

/// A dead key's accent with the next key's character: the accented
/// letter, or the accent alone (`Space`).
pub fn compose(accent: char, base: char) -> Option<char> {
    if base == ' ' {
        return Some(accent);
    }
    const TABLE: &[(char, &str, &str)] = &[
        // accent, the letters, the same with it
        ('´', "aeiouyAEIOUY", "áéíóúýÁÉÍÓÚÝ"),
        ('`', "aeiouAEIOU", "àèìòùÀÈÌÒÙ"),
        ('^', "aeiouAEIOU", "âêîôûÂÊÎÔÛ"),
        ('¨', "aeiouyAEIOU", "äëïöüÿÄËÏÖÜ"),
        ('~', "anoANO", "ãñõÃÑÕ"),
    ];
    let (_, plain, marked) = TABLE.iter().find(|(a, _, _)| *a == accent)?;
    let index = plain.chars().position(|c| c == base)?;
    marked.chars().nth(index)
}

impl Layout {
    /// The ANSI code page of its language: what an ANSI window's WM_CHAR
    /// is in (Windows-1250 for Polish, 1252 for the others), #696.
    pub fn code_page(&self) -> u32 {
        crate::win32::unicode::code_page_of_language(self.klid & 0xFFFF)
    }

    /// A typed character (UTF-16) as an ANSI window gets it on Windows
    /// while this layout is on: its byte in the layout's code page, its
    /// best fit or `?` without one (#707) (`unicode::ansi_char_in`, which GetMessageA and an ANSI
    /// window procedure convert WM_CHAR with).
    pub fn ansi_char(&self, unit: u32) -> u32 {
        crate::win32::unicode::ansi_char_in(unit, self.code_page())
    }

    pub fn hkl(&self) -> u32 {
        hkl_of_klid(self.klid)
    }

    /// The key's place in the rows: (row, index).
    fn place(&self, scan: u8) -> Option<(&Row, usize)> {
        self.rows.iter().find_map(|row| {
            let index = scan.wrapping_sub(row.0) as usize;
            (index < row.1.chars().count()).then_some((row, index))
        })
    }

    /// What the key types alone and with Shift ('\0': nothing).
    fn plain(&self, scan: u8) -> Option<(char, char)> {
        let (row, index) = self.place(scan)?;
        Some((row.1.chars().nth(index)?, row.2.chars().nth(index).unwrap_or('\0')))
    }

    /// What key `scan` (set 1, not extended) types at `level`, if it is
    /// one of the layout's keys and types anything there.
    pub fn typed(&self, scan: u8, level: Level) -> Option<Typed> {
        let (alone, shifted) = if level.altgr && self.altgr {
            let &(_, alone, shifted) = self.third.iter().find(|t| t.0 == scan)?;
            (alone, shifted)
        } else if level.altgr {
            // Ctrl+Alt with a layout without AltGr: nothing.
            return None;
        } else {
            self.plain(scan)?
        };
        // Caps Lock: Shift for letters (Shift undoes it), and on the
        // digits row of a layout that has it so.
        let letter = alone.is_alphabetic() && alone.is_lowercase() && shifted != '\0' && alone.to_uppercase().next() == Some(shifted);
        let digits = self.caps_digits && (0x02..=0x0D).contains(&scan) && !level.altgr;
        let shift = if level.caps && (letter || digits) { !level.shift } else { level.shift };
        let c = if shift { shifted } else { alone };
        if c == '\0' {
            return None;
        }
        let dead = self.dead.iter().any(|&(s, sh, ag)| s == scan && sh == shift && ag == (level.altgr && self.altgr));
        Some(if dead { Typed::Dead(c) } else { Typed::Char(c) })
    }

    /// The virtual key of key `scan` (set 1, not extended) of the main
    /// block, as Windows' layout gives it: a letter's is the letter (Z is
    /// where the layout has it), the digits row's the digits, the others'
    /// the OEM key Windows names there; None for keys outside the tables.
    pub fn virtual_key(&self, scan: u8) -> Option<u32> {
        let (alone, _) = self.plain(scan)?;
        if scan == 0x39 {
            return Some(0x20);
        }
        if (0x02..=0x0B).contains(&scan) {
            return Some(if scan == 0x0B { 0x30 } else { 0x31 + (scan - 0x02) as u32 });
        }
        if alone.is_ascii_alphabetic() {
            return Some(alone.to_ascii_uppercase() as u32);
        }
        if let Some(&(_, vk)) = self.oem.iter().find(|o| o.0 == scan) {
            return Some(vk);
        }
        // The key between left Shift and Z: VK_OEM_102 everywhere.
        if scan == 0x56 {
            return Some(0xE2);
        }
        // The OEM key US has there.
        let us = US.plain(scan).map_or(alone, |(c, _)| c);
        Some(oem_key(us).or_else(|| oem_key(alone)).unwrap_or(0xBA))
    }

    /// The key (scan code) of a virtual key in this layout, for the keys
    /// of its main block.
    pub fn scan_of(&self, vk: u32) -> Option<u8> {
        self.rows.iter().flat_map(|row| (0..row.1.chars().count()).map(move |i| row.0 + i as u8)).find(|&scan| self.virtual_key(scan) == Some(vk))
    }

    /// Where a character is: the key and the level (`VkKeyScan`).
    pub fn find(&self, c: char) -> Option<(u8, Level)> {
        let keys: Vec<u8> = self.rows.iter().flat_map(|row| (0..row.1.chars().count()).map(move |i| row.0 + i as u8)).collect();
        let levels = [Level::default(), Level { shift: true, ..Level::default() }, Level { altgr: true, ..Level::default() }, Level { shift: true, altgr: true, caps: false }];
        levels.iter().find_map(|&level| keys.iter().find(|&&scan| self.typed(scan, level).is_some_and(|t| t.char() == c)).map(|&scan| (scan, level)))
    }

    /// The text a screen reader and the tooltip give for it.
    pub fn described(&self) -> String {
        format!("{}, {} keyboard", self.language, self.name)
    }
}

/// The OEM virtual key a punctuation character names (US places).
fn oem_key(c: char) -> Option<u32> {
    Some(match c {
        ';' => 0xBA,
        '=' | '+' => 0xBB,
        ',' => 0xBC,
        '-' => 0xBD,
        '.' => 0xBE,
        '/' => 0xBF,
        '`' => 0xC0,
        '[' => 0xDB,
        '\\' => 0xDC,
        ']' => 0xDD,
        '\'' => 0xDE,
        '<' => 0xE2,
        _ => return None,
    })
}

// ── The session ──────────────────────────────────────────────────────────

const MAX_LOADED: usize = 16;

/// The layout of whatever has not chosen one (the shell, new programs),
/// 0 for US.
static CURRENT: AtomicU32 = AtomicU32::new(0);
/// The session's layouts (the user's, in their order; `GetKeyboardLayoutList`).
static LOADED: [AtomicU32; MAX_LOADED] = [const { AtomicU32::new(0) }; MAX_LOADED];
static LOADED_LEN: AtomicUsize = AtomicUsize::new(0);

/// The layout new programs start with.
pub fn current() -> u32 {
    match CURRENT.load(Ordering::Acquire) {
        0 => HKL_US,
        hkl => hkl,
    }
}

pub fn set_current(hkl: u32) {
    CURRENT.store(hkl, Ordering::Release);
}

/// The session's layouts, in the user's order (at least the current one).
pub fn loaded() -> Vec<u32> {
    let len = LOADED_LEN.load(Ordering::Acquire).min(MAX_LOADED);
    let mut list: Vec<u32> = LOADED[..len].iter().map(|h| h.load(Ordering::Acquire)).filter(|&h| h != 0).collect();
    if list.is_empty() {
        list.push(current());
    }
    list
}

/// The user's layouts, as the shell has them.
pub fn set_loaded(list: &[u32]) {
    let len = list.len().min(MAX_LOADED);
    for (slot, hkl) in LOADED.iter().zip(list.iter().take(len)) {
        slot.store(*hkl, Ordering::Release);
    }
    LOADED_LEN.store(len, Ordering::Release);
}

/// `LoadKeyboardLayout`: one more layout for the session (kept until the
/// shell sets the user's again).
pub fn load(hkl: u32) {
    let list = loaded();
    if !list.contains(&hkl) {
        let mut list = list;
        list.push(hkl);
        set_loaded(&list);
    }
}

/// The layout after (or before, `back`) `from` in `list`, round.
pub fn step(list: &[u32], from: u32, back: bool) -> Option<u32> {
    if list.is_empty() {
        return None;
    }
    let at = list.iter().position(|&h| h == from);
    let n = list.len();
    Some(match (at, back) {
        (Some(i), false) => list[(i + 1) % n],
        (Some(i), true) => list[(i + n - 1) % n],
        (None, _) => list[0],
    })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    const PLAIN: Level = Level { shift: false, altgr: false, caps: false };
    const SHIFT: Level = Level { shift: true, altgr: false, caps: false };
    const ALTGR: Level = Level { shift: false, altgr: true, caps: false };
    const SHIFT_ALTGR: Level = Level { shift: true, altgr: true, caps: false };
    const CAPS: Level = Level { shift: false, altgr: false, caps: true };

    fn ch(layout: &Layout, scan: u8, level: Level) -> Option<char> {
        layout.typed(scan, level).map(Typed::char)
    }

    #[test]
    fn hkls_and_klids_are_windows() {
        assert_eq!(POLISH.hkl(), 0x0415_0415);
        assert_eq!(UK.hkl(), 0x0809_0809);
        assert_eq!(US.hkl(), HKL_US);
        assert_eq!(klid_text(GERMAN.klid), "00000407");
        assert_eq!(parse_klid("0000040c"), Some(0x40C));
        assert_eq!(by_klid(0x40C), Some(&FRENCH));
        assert_eq!(by_hkl(0x0415_0415), Some(&POLISH));
        assert_eq!(by_hkl(0xF002_0407).map(|l| l.klid), Some(0x407), "another layout of the language");
        assert_eq!(of(0x0419_0419), &US, "unknown: US");
        assert_eq!(POLISH.described(), "Polish, Polish (Programmers) keyboard");
    }

    #[test]
    fn us_types_as_the_desktop_always_did() {
        assert_eq!(ch(&US, 0x1E, PLAIN), Some('a'));
        assert_eq!(ch(&US, 0x1E, SHIFT), Some('A'));
        assert_eq!(ch(&US, 0x1E, CAPS), Some('A'));
        assert_eq!(ch(&US, 0x1E, Level { shift: true, caps: true, altgr: false }), Some('a'));
        assert_eq!(ch(&US, 0x02, CAPS), Some('1'), "Caps Lock is for letters");
        assert_eq!(ch(&US, 0x29, SHIFT), Some('~'));
        assert_eq!(ch(&US, 0x2B, PLAIN), Some('\\'));
        assert_eq!(ch(&US, 0x35, SHIFT), Some('?'));
        assert_eq!(ch(&US, 0x1E, ALTGR), None, "no AltGr");
        assert_eq!(US.virtual_key(0x2C), Some(0x5A));
        assert_eq!(US.virtual_key(0x27), Some(0xBA));
        assert_eq!(US.virtual_key(0x0C), Some(0xBD));
        assert_eq!(US.virtual_key(0x29), Some(0xC0));
        assert_eq!(US.virtual_key(0x56), Some(0xE2));
        assert_eq!(US.virtual_key(0x39), Some(0x20));
    }

    #[test]
    fn polish_programmers_types_its_letters_with_altgr() {
        let pairs = [(0x1E, 'ą', 'Ą'), (0x2E, 'ć', 'Ć'), (0x12, 'ę', 'Ę'), (0x26, 'ł', 'Ł'), (0x31, 'ń', 'Ń'), (0x18, 'ó', 'Ó'), (0x1F, 'ś', 'Ś'), (0x2D, 'ź', 'Ź'), (0x2C, 'ż', 'Ż')];
        for (scan, small, capital) in pairs {
            assert_eq!(ch(&POLISH, scan, ALTGR), Some(small));
            assert_eq!(ch(&POLISH, scan, SHIFT_ALTGR), Some(capital));
            assert_eq!(ch(&POLISH, scan, Level { altgr: true, caps: true, shift: false }), Some(capital), "Caps Lock too");
        }
        assert_eq!(ch(&POLISH, 0x16, ALTGR), Some('€'));
        assert_eq!(ch(&POLISH, 0x1E, PLAIN), Some('a'), "US otherwise");
        assert_eq!(ch(&POLISH, 0x14, ALTGR), None, "AltGr+T: nothing");
        assert_eq!(POLISH.virtual_key(0x1E), Some(0x41));
        assert_eq!(POLISH.charset, 238);
        assert_eq!(POLISH.find('ż'), Some((0x2C, ALTGR)));
    }

    #[test]
    fn german_is_qwertz_with_umlauts_eszett_dead_accents_and_altgr() {
        assert_eq!(ch(&GERMAN, 0x15, PLAIN), Some('z'));
        assert_eq!(ch(&GERMAN, 0x2C, PLAIN), Some('y'));
        assert_eq!(GERMAN.virtual_key(0x15), Some(0x5A), "Ctrl+Z is where Z is");
        assert_eq!(GERMAN.virtual_key(0x2C), Some(0x59));
        assert_eq!(ch(&GERMAN, 0x28, PLAIN), Some('ä'));
        assert_eq!(ch(&GERMAN, 0x28, CAPS), Some('Ä'));
        assert_eq!(ch(&GERMAN, 0x27, SHIFT), Some('Ö'));
        assert_eq!(ch(&GERMAN, 0x1A, PLAIN), Some('ü'));
        assert_eq!(ch(&GERMAN, 0x0C, PLAIN), Some('ß'));
        assert_eq!(ch(&GERMAN, 0x0C, CAPS), Some('ß'), "no capital: Shift gives ?");
        assert_eq!(ch(&GERMAN, 0x0C, SHIFT), Some('?'));
        assert_eq!(ch(&GERMAN, 0x03, SHIFT), Some('"'));
        assert_eq!(ch(&GERMAN, 0x10, ALTGR), Some('@'));
        assert_eq!(ch(&GERMAN, 0x12, ALTGR), Some('€'));
        assert_eq!(ch(&GERMAN, 0x0C, ALTGR), Some('\\'));
        assert_eq!(ch(&GERMAN, 0x56, PLAIN), Some('<'));
        assert_eq!(ch(&GERMAN, 0x56, ALTGR), Some('|'));
        assert_eq!(GERMAN.typed(0x0D, PLAIN), Some(Typed::Dead('´')));
        assert_eq!(GERMAN.typed(0x0D, SHIFT), Some(Typed::Dead('`')));
        assert_eq!(GERMAN.typed(0x29, PLAIN), Some(Typed::Dead('^')));
        assert_eq!(GERMAN.typed(0x29, SHIFT), Some(Typed::Char('°')));
        assert_eq!(GERMAN.find('@'), Some((0x10, ALTGR)));
        assert_eq!(GERMAN.find('Z'), Some((0x15, SHIFT)));
        assert_eq!(GERMAN.scan_of(0x5A), Some(0x15));
    }

    #[test]
    fn french_is_azerty_with_caps_on_the_digits_row() {
        assert_eq!(ch(&FRENCH, 0x10, PLAIN), Some('a'));
        assert_eq!(FRENCH.virtual_key(0x10), Some(0x41));
        assert_eq!(FRENCH.virtual_key(0x27), Some(0x4D), "M right of L");
        assert_eq!(FRENCH.virtual_key(0x32), Some(0xBC), "the comma where US has M");
        assert_eq!(FRENCH.virtual_key(0x03), Some(0x32), "the digits row's keys are the digits");
        assert_eq!(ch(&FRENCH, 0x03, PLAIN), Some('é'));
        assert_eq!(ch(&FRENCH, 0x03, SHIFT), Some('2'));
        assert_eq!(ch(&FRENCH, 0x03, CAPS), Some('2'));
        assert_eq!(ch(&FRENCH, 0x0B, ALTGR), Some('@'));
        assert_eq!(FRENCH.typed(0x1A, PLAIN), Some(Typed::Dead('^')));
        assert_eq!(FRENCH.typed(0x1A, SHIFT), Some(Typed::Dead('¨')));
        assert_eq!(FRENCH.typed(0x03, ALTGR), Some(Typed::Dead('~')));
        assert_eq!(ch(&FRENCH, 0x29, SHIFT), None);
    }

    #[test]
    fn dead_keys_compose() {
        assert_eq!(compose('^', 'e'), Some('ê'));
        assert_eq!(compose('´', 'E'), Some('É'));
        assert_eq!(compose('¨', 'u'), Some('ü'));
        assert_eq!(compose('~', 'n'), Some('ñ'));
        assert_eq!(compose('`', 'a'), Some('à'));
        assert_eq!(compose('^', ' '), Some('^'));
        assert_eq!(compose('^', 'x'), None);
    }

    #[test]
    fn every_layout_types_each_of_its_keys_and_finds_it_back() {
        for layout in LAYOUTS {
            for (first, alone, _) in layout.rows {
                for (i, c) in alone.chars().enumerate() {
                    let scan = first + i as u8;
                    assert!(layout.virtual_key(scan).is_some(), "{} {scan:#x}", layout.name);
                    if c == '\0' {
                        continue;
                    }
                    let (found, level) = layout.find(c).unwrap_or_else(|| panic!("{} {c}", layout.name));
                    assert_eq!(ch(layout, found, level), Some(c));
                }
            }
            // Two keys never share a letter's virtual key.
            for vk in 0x41..=0x5A {
                assert!(layout.scan_of(vk).is_some(), "{} has {}", layout.name, vk as u8 as char);
            }
        }
    }

    #[test]
    fn stepping_goes_round_both_ways() {
        let list = [HKL_US, POLISH.hkl(), GERMAN.hkl()];
        assert_eq!(step(&list, HKL_US, false), Some(POLISH.hkl()));
        assert_eq!(step(&list, GERMAN.hkl(), false), Some(HKL_US));
        assert_eq!(step(&list, HKL_US, true), Some(GERMAN.hkl()));
        assert_eq!(step(&list, 0x0419_0419, false), Some(HKL_US), "not in the list: the first");
        assert_eq!(step(&[], HKL_US, false), None);
    }

    #[test]
    fn an_ansi_window_gets_the_byte_of_the_layouts_code_page() {
        // #505: Polish is Windows-1250 (ą 0xB9, ł 0xB3, € 0x80); German
        // is 1252 (ä 0xE4, ß 0xDF); neither has a byte for the other's.
        assert_eq!(POLISH.code_page(), 1250);
        assert_eq!(POLISH.ansi_char('ą' as u32), 0xB9);
        assert_eq!(POLISH.ansi_char('ł' as u32), 0xB3);
        assert_eq!(POLISH.ansi_char('€' as u32), 0x80);
        assert_eq!(POLISH.ansi_char('a' as u32), 'a' as u32);
        assert_eq!(POLISH.ansi_char('ó' as u32), 0xF3);
        assert_eq!(POLISH.ansi_char(0xB9), 0xB9, "a byte a program posted stays");
        assert_eq!(POLISH.ansi_char('ğ' as u32), 'g' as u32, "none in 1250: its best fit (#707)");
        assert_eq!(GERMAN.code_page(), 1252);
        assert_eq!(GERMAN.ansi_char('ä' as u32), 0xE4);
        assert_eq!(GERMAN.ansi_char('ß' as u32), 0xDF);
        assert_eq!(GERMAN.ansi_char('ą' as u32), 'a' as u32);
        assert_eq!(GERMAN.ansi_char('中' as u32), '?' as u32);
        assert_eq!(GERMAN.ansi_char('€' as u32), 0x80, "1252's euro (#695)");
        for layout in LAYOUTS {
            // WM_INPUTLANGCHANGE's character set is its code page's (#696).
            assert_eq!(layout.charset, crate::win32::unicode::charset_of_code_page(layout.code_page()), "{}", layout.name);
            for &(_, plain, shifted) in layout.third {
                for c in [plain, shifted].into_iter().filter(|&c| c != '\0') {
                    assert_ne!(layout.ansi_char(c as u32), '?' as u32, "{} has a byte for {c}", layout.name);
                }
            }
            // So does every key it types (both levels).
            for scan in 0..0x60u8 {
                for level in [Level::default(), Level { shift: true, ..Level::default() }] {
                    if let Some(Typed::Char(c)) = layout.typed(scan, level) {
                        if c as u32 >= 0x20 && c != '?' {
                            assert_ne!(layout.ansi_char(c as u32), '?' as u32, "{} types {c}", layout.name);
                        }
                    }
                }
            }
        }
    }
}
