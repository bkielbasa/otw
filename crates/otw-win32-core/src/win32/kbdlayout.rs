//! Keyboard layouts (#505, #22, #693): which character each key of the
//! main block types, with Shift, AltGr and Caps Lock, and which virtual
//! key it is, for the layouts OTW knows; and the session's layouts (those
//! the user has, and the one new programs start with).
//!
//! A layout is named as Windows names it: its KLID ("00000415", the
//! registry's `Keyboard Layout\Preload` values and `LoadKeyboardLayout`'s
//! argument) and its HKL (`0x04150415`: the language in the low word, the
//! layout in the high one; `0xF0070415` for a language's second layout,
//! Polish (214), its registry `Layout Id` 7), what `GetKeyboardLayout`
//! and `WM_INPUTLANGCHANGE` carry.
//!
//! The keys are Windows' own (`tables`, generated from the KBD*.DLL
//! tables by scripts/gen-kbdtables.py): set 1 scan codes, as the desktop
//! has them, for the main block (the digits row, the three letter rows,
//! the key left of 1, the one by Enter, the one between left Shift and Z,
//! Space), each layout's dead keys and what they compose, and the keypad's
//! decimal key. GetKeyNameText's names are in the layout's language
//! (#701), in OTW's own words (scripts/kbdkeynames.py), not Windows'. The
//! rest (arrows, the keypad, function keys) is the same in every layout.
//!
//! Pure: tables and functions of them, tested here. The session state at
//! the end is a few atomics (the kernel and every program share it).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

mod tables;
mod ctrl;
pub use ctrl::ctrl_char;

/// A key of a layout's main block, as Windows' layout has it.
#[derive(Debug, PartialEq, Eq)]
pub struct Key {
    pub scan: u8,
    pub vk: u8,
    /// Caps Lock: 1 works as Shift (CAPLOK), 2 types `sg` (SGCAPS), 4
    /// works as Shift with AltGr too (CAPLOKALTGR).
    pub caps: u8,
    /// What it types alone, with Shift, with AltGr, with Shift+AltGr
    /// ('\0': nothing).
    pub chars: [char; 4],
    /// Which of `chars` (bits 0-3) and `sg` (bits 4-5) are dead keys.
    pub dead: u8,
    /// An SGCAPS key's characters with Caps Lock, alone and with Shift.
    pub sg: [char; 2],
}

/// GetKeyNameText's names: of keys (set 1 scan codes), of extended keys,
/// and of dead keys (by their accent).
#[derive(Debug, PartialEq, Eq)]
pub struct KeyNames {
    pub plain: &'static [(u8, &'static str)],
    pub ext: &'static [(u8, &'static str)],
    pub dead: &'static [(char, &'static str)],
}

/// A Windows keyboard layout's tables (one KBD*.DLL).
#[derive(Debug, PartialEq, Eq)]
pub struct Table {
    /// The right Alt key is AltGr (KLLF_ALTGR).
    pub altgr: bool,
    /// What the keypad's decimal key types (',' in German).
    pub decimal: char,
    /// In the DLL's order (VkKeyScan finds a character in it).
    pub keys: &'static [Key],
    /// Dead keys: the accent, and what it makes of each character.
    pub dead: &'static [(char, &'static [(char, char)])],
    pub names: &'static KeyNames,
}

/// A layout.
#[derive(Debug, PartialEq, Eq)]
pub struct Layout {
    /// The KLID, as a number (`0x00000415`).
    pub klid: u32,
    /// The HKL programs see (`0x04150415`; Spanish's language is Spain's
    /// modern sort, 0x0C0A: `0x040A0C0A`).
    hkl: u32,
    /// What the notification area shows: the language, three letters.
    pub short: &'static str,
    /// Told apart from another layout of the same language (`US`, `UK`).
    pub tag: &'static str,
    /// Windows' name of the layout ("Polish (Programmers)").
    pub name: &'static str,
    /// The language ("Polish", "English (United States)").
    pub language: &'static str,
    /// The character set `WM_INPUTLANGCHANGE` carries (ANSI_CHARSET 0,
    /// EASTEUROPE_CHARSET 238, RUSSIAN_CHARSET 204).
    pub charset: u32,
    /// The right Alt key is AltGr (Windows' KLLF_ALTGR): programs see it
    /// as Ctrl+Alt, and it types the third level.
    pub altgr: bool,
    pub table: &'static Table,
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

/// A layout of Windows' tables `table`: the language's first layout (its
/// HKL is the KLID's language twice) unless `hkl` says otherwise.
#[allow(clippy::too_many_arguments)]
const fn layout(klid: u32, hkl: u32, short: &'static str, tag: &'static str, name: &'static str, language: &'static str, charset: u32, table: &'static Table) -> Layout {
    let hkl = if hkl == 0 { hkl_of_klid(klid) } else { hkl };
    Layout { klid, hkl, short, tag, name, language, charset, altgr: table.altgr, table }
}

pub const US: Layout = layout(0x0000_0409, 0, "ENG", "US", "US", "English (United States)", 0, &tables::KBDUS);
pub const UK: Layout = layout(0x0000_0809, 0, "ENG", "UK", "United Kingdom", "English (United Kingdom)", 0, &tables::KBDUK);
pub const US_INTERNATIONAL: Layout = layout(0x0002_0409, 0xF001_0409, "ENG", "INT", "United States-International", "English (United States)", 0, &tables::KBDUSX);
pub const GERMAN: Layout = layout(0x0000_0407, 0, "DEU", "DE", "German", "German (Germany)", 0, &tables::KBDGR);
pub const SWISS_GERMAN: Layout = layout(0x0000_0807, 0, "DEU", "CH", "Swiss German", "German (Switzerland)", 0, &tables::KBDSG);
pub const FRENCH: Layout = layout(0x0000_040C, 0, "FRA", "FR", "French", "French (France)", 0, &tables::KBDFR);
pub const SWISS_FRENCH: Layout = layout(0x0000_100C, 0, "FRA", "CH", "Swiss French", "French (Switzerland)", 0, &tables::KBDSF);
pub const SPANISH: Layout = layout(0x0000_040A, 0x040A_0C0A, "SPA", "ES", "Spanish", "Spanish (Spain)", 0, &tables::KBDSP);
pub const ITALIAN: Layout = layout(0x0000_0410, 0, "ITA", "IT", "Italian", "Italian (Italy)", 0, &tables::KBDIT);
pub const DANISH: Layout = layout(0x0000_0406, 0, "DAN", "DA", "Danish", "Danish (Denmark)", 0, &tables::KBDDA);
pub const NORWEGIAN: Layout = layout(0x0000_0414, 0, "NOB", "NO", "Norwegian", "Norwegian Bokmål (Norway)", 0, &tables::KBDNO);
pub const SWEDISH: Layout = layout(0x0000_041D, 0, "SWE", "SV", "Swedish", "Swedish (Sweden)", 0, &tables::KBDSW);
pub const FINNISH: Layout = layout(0x0000_040B, 0, "FIN", "FI", "Finnish", "Finnish (Finland)", 0, &tables::KBDFI);
pub const POLISH: Layout = layout(0x0000_0415, 0, "POL", "PL", "Polish (Programmers)", "Polish", 238, &tables::KBDPL1);
pub const POLISH_214: Layout = layout(0x0001_0415, 0xF007_0415, "POL", "214", "Polish (214)", "Polish", 238, &tables::KBDPL);
pub const CZECH: Layout = layout(0x0000_0405, 0, "CES", "CS", "Czech", "Czech (Czechia)", 238, &tables::KBDCZ);
pub const HUNGARIAN: Layout = layout(0x0000_040E, 0, "HUN", "HU", "Hungarian", "Hungarian (Hungary)", 238, &tables::KBDHU);
pub const RUSSIAN: Layout = layout(0x0000_0419, 0, "RUS", "RU", "Russian", "Russian (Russia)", 204, &tables::KBDRU);

/// Every layout OTW has, in the order Settings lists them.
pub const LAYOUTS: &[&Layout] = &[
    &US,
    &UK,
    &US_INTERNATIONAL,
    &GERMAN,
    &SWISS_GERMAN,
    &FRENCH,
    &SWISS_FRENCH,
    &SPANISH,
    &ITALIAN,
    &DANISH,
    &NORWEGIAN,
    &SWEDISH,
    &FINNISH,
    &POLISH,
    &POLISH_214,
    &CZECH,
    &HUNGARIAN,
    &RUSSIAN,
];

/// The HKL of US English, what a session without a choice has.
pub const HKL_US: u32 = 0x0409_0409;

/// The HKL of a KLID (`0x00000415` → `0x04150415`): the language in both
/// words, as Windows makes it for a layout that is its language's first.
pub const fn hkl_of_klid(klid: u32) -> u32 {
    let language = klid & 0xFFFF;
    language << 16 | language
}

/// The layout of a KLID.
pub fn by_klid(klid: u32) -> Option<&'static Layout> {
    LAYOUTS.iter().copied().find(|l| l.klid == klid)
}

/// The layout of an HKL (its language's first, when the high word is a
/// layout of the language OTW does not have).
pub fn by_hkl(hkl: u32) -> Option<&'static Layout> {
    LAYOUTS.iter().copied().find(|l| l.hkl() == hkl).or_else(|| LAYOUTS.iter().copied().find(|l| l.hkl & 0xFFFF == hkl & 0xFFFF))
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
        self.hkl
    }

    /// The key at `scan` (set 1, not extended) of the main block.
    fn key(&self, scan: u8) -> Option<&'static Key> {
        self.table.keys.iter().find(|k| k.scan == scan)
    }

    /// What key `scan` (set 1, not extended) types at `level`, if it is
    /// one of the layout's keys and types anything there. Caps Lock works
    /// as the layout says for each key, as Windows' does: as Shift (and
    /// Shift undoes it), with AltGr too for some, or another character
    /// altogether (Czech and Swiss SGCAPS keys: Caps Lock+š is Š, though
    /// Shift+š is 3).
    pub fn typed(&self, scan: u8, level: Level) -> Option<Typed> {
        let key = self.key(scan)?;
        if level.altgr && !self.altgr {
            // Ctrl+Alt with a layout without AltGr: nothing.
            return None;
        }
        let mut shift = level.shift;
        let (c, dead_bit) = if level.caps && !level.altgr && key.caps & 2 != 0 {
            let at = usize::from(shift);
            (key.sg[at], 4 + at)
        } else {
            if level.caps && (if level.altgr { key.caps & 4 != 0 } else { key.caps & 1 != 0 }) {
                shift = !shift;
            }
            let at = usize::from(level.altgr) * 2 + usize::from(shift);
            (key.chars[at], at)
        };
        if c == '\0' {
            return None;
        }
        Some(if key.dead & 1 << dead_bit != 0 { Typed::Dead(c) } else { Typed::Char(c) })
    }

    /// A dead key's accent with the next key's character, as the layout
    /// composes them: the accented letter, the accent alone (`Space`), or
    /// None when the two do not go together (both are typed).
    pub fn compose(&self, accent: char, base: char) -> Option<char> {
        let (_, pairs) = self.table.dead.iter().find(|(a, _)| *a == accent)?;
        pairs.iter().find(|(b, _)| *b == base).map(|&(_, c)| c)
    }

    /// The virtual key of key `scan` (set 1, not extended) of the main
    /// block, as Windows' layout gives it (a German Z is where it has Z,
    /// a Russian Я is VK_Z); None for keys outside the tables.
    pub fn virtual_key(&self, scan: u8) -> Option<u32> {
        self.key(scan).map(|k| u32::from(k.vk))
    }

    /// The key (scan code) of a virtual key in this layout, for the keys
    /// of its main block.
    pub fn scan_of(&self, vk: u32) -> Option<u8> {
        self.table.keys.iter().find(|k| u32::from(k.vk) == vk).map(|k| k.scan)
    }

    /// Where a character is: the key and the level (`VkKeyScan`), the
    /// first in the layout's own order, as Windows looks.
    pub fn find(&self, c: char) -> Option<(u8, Level)> {
        let levels = [Level::default(), Level { shift: true, ..Level::default() }, Level { altgr: true, ..Level::default() }, Level { shift: true, altgr: true, caps: false }];
        self.table.keys.iter().find_map(|key| levels.iter().find(|&&level| self.typed(key.scan, level).is_some_and(|t| t.char() == c)).map(|&level| (key.scan, level)))
    }

    /// What the keypad's decimal key types (VK_DECIMAL; ',' in German).
    pub fn decimal(&self) -> char {
        self.table.decimal
    }

    /// GetKeyNameText's name of a key in the layout's language (German
    /// Ctrl is "Strg"; OTW's names, scripts/kbdkeynames.py), None for the
    /// keys it names by their character.
    pub fn key_name(&self, scan: u8, extended: bool) -> Option<&'static str> {
        let names = if extended { self.table.names.ext } else { self.table.names.plain };
        names.iter().find(|(s, _)| *s == scan).map(|&(_, name)| name)
    }

    /// A dead key's name (German ´: "Akut-Akzent"), if the layout has one.
    pub fn dead_key_name(&self, accent: char) -> Option<&'static str> {
        self.table.names.dead.iter().find(|(a, _)| *a == accent).map(|&(_, name)| name)
    }

    /// The text a screen reader and the tooltip give for it.
    pub fn described(&self) -> String {
        format!("{}, {} keyboard", self.language, self.name)
    }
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
    const SHIFT_CAPS: Level = Level { shift: true, altgr: false, caps: true };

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
        assert_eq!(of(0x0422_0422), &US, "unknown (Ukrainian): US");
        assert_eq!(POLISH.described(), "Polish, Polish (Programmers) keyboard");
        // #693: a language's second layout has its registry Layout Id in
        // the high word (Polish (214): 7, US-International: 1); Spanish
        // is the modern sort's language (0x0C0A) with layout 040A.
        assert_eq!(POLISH_214.hkl(), 0xF007_0415);
        assert_eq!(by_klid(0x0001_0415), Some(&POLISH_214));
        assert_eq!(by_hkl(0xF007_0415), Some(&POLISH_214));
        assert_eq!(US_INTERNATIONAL.hkl(), 0xF001_0409);
        assert_eq!(klid_text(US_INTERNATIONAL.klid), "00020409");
        assert_eq!(SPANISH.hkl(), 0x040A_0C0A);
        assert_eq!(by_hkl(0x040A_0C0A), Some(&SPANISH));
        assert_eq!(SWISS_FRENCH.hkl(), 0x100C_100C);
        assert_eq!(SWISS_GERMAN.hkl(), 0x0807_0807);
        assert_eq!(RUSSIAN.hkl(), 0x0419_0419);
        assert_eq!((CZECH.charset, HUNGARIAN.charset, POLISH_214.charset, RUSSIAN.charset, SWEDISH.charset), (238, 238, 238, 204, 0));
        // Every layout is told apart: its KLID, its HKL, and its tag among
        // those of its language.
        for (i, a) in LAYOUTS.iter().enumerate() {
            for b in &LAYOUTS[i + 1..] {
                assert_ne!(a.klid, b.klid);
                assert_ne!(a.hkl(), b.hkl());
                assert!(a.short != b.short || a.tag != b.tag, "{} {}", a.name, b.name);
            }
            assert_eq!(by_hkl(a.hkl()), Some(*a));
            assert_eq!(by_klid(a.klid), Some(*a));
        }
    }

    #[test]
    fn us_types_as_the_desktop_always_did() {
        assert_eq!(ch(&US, 0x1E, PLAIN), Some('a'));
        assert_eq!(ch(&US, 0x1E, SHIFT), Some('A'));
        assert_eq!(ch(&US, 0x1E, CAPS), Some('A'));
        assert_eq!(ch(&US, 0x1E, SHIFT_CAPS), Some('a'));
        assert_eq!(ch(&US, 0x02, CAPS), Some('1'), "Caps Lock is for letters");
        assert_eq!(ch(&US, 0x29, SHIFT), Some('~'));
        assert_eq!(ch(&US, 0x2B, PLAIN), Some('\\'));
        assert_eq!(ch(&US, 0x35, SHIFT), Some('?'));
        assert_eq!(ch(&US, 0x39, PLAIN), Some(' '));
        assert_eq!(ch(&US, 0x1E, ALTGR), None, "no AltGr");
        assert!(!US.altgr);
        assert_eq!(US.virtual_key(0x2C), Some(0x5A));
        assert_eq!(US.virtual_key(0x27), Some(0xBA));
        assert_eq!(US.virtual_key(0x0C), Some(0xBD));
        assert_eq!(US.virtual_key(0x29), Some(0xC0));
        assert_eq!(US.virtual_key(0x56), Some(0xE2));
        assert_eq!(US.virtual_key(0x39), Some(0x20));
        assert_eq!(US.virtual_key(0x3B), None, "F1: not the main block's");
        assert_eq!(US.decimal(), '.');
    }

    #[test]
    fn uk_has_its_pound_and_altgr_vowels() {
        assert_eq!(ch(&UK, 0x04, SHIFT), Some('£'));
        assert_eq!(ch(&UK, 0x03, SHIFT), Some('"'));
        assert_eq!(ch(&UK, 0x28, SHIFT), Some('@'));
        assert_eq!(ch(&UK, 0x2B, PLAIN), Some('#'));
        assert_eq!(ch(&UK, 0x05, ALTGR), Some('€'));
        assert_eq!(ch(&UK, 0x29, ALTGR), Some('¦'));
        assert_eq!(ch(&UK, 0x1E, ALTGR), Some('á'));
        assert_eq!(ch(&UK, 0x1E, SHIFT_ALTGR), Some('Á'));
        assert_eq!(UK.virtual_key(0x28), Some(0xC0));
        assert_eq!(UK.virtual_key(0x29), Some(0xDF));
        assert_eq!(UK.virtual_key(0x2B), Some(0xDE));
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
        assert_eq!(POLISH.decimal(), ',', "the keypad's decimal key types a comma (#701)");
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
        assert_eq!(ch(&GERMAN, 0x0C, CAPS), Some('?'), "KBDGR's ß key is CAPLOK: Caps Lock is Shift");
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
        // ß ´ ü + ö ä ^ # -: Windows' VK_OEM_* there.
        for (scan, vk) in [(0x0C, 0xDB), (0x0D, 0xDD), (0x1A, 0xBA), (0x1B, 0xBB), (0x27, 0xC0), (0x28, 0xDE), (0x29, 0xDC), (0x2B, 0xBF), (0x35, 0xBD)] {
            assert_eq!(GERMAN.virtual_key(scan), Some(vk), "{scan:#x}");
        }
        assert_eq!(GERMAN.decimal(), ',');
    }

    #[test]
    fn french_is_azerty_with_caps_on_the_digits_row() {
        assert_eq!(ch(&FRENCH, 0x10, PLAIN), Some('a'));
        assert_eq!(FRENCH.virtual_key(0x10), Some(0x41));
        assert_eq!(FRENCH.virtual_key(0x27), Some(0x4D), "M right of L");
        assert_eq!(FRENCH.virtual_key(0x32), Some(0xBC), "the comma where US has M");
        assert_eq!(FRENCH.virtual_key(0x03), Some(0x32), "the digits row's keys are the digits");
        assert_eq!(FRENCH.virtual_key(0x35), Some(0xDF), "! is VK_OEM_8");
        assert_eq!(ch(&FRENCH, 0x03, PLAIN), Some('é'));
        assert_eq!(ch(&FRENCH, 0x03, SHIFT), Some('2'));
        assert_eq!(ch(&FRENCH, 0x03, CAPS), Some('2'));
        assert_eq!(ch(&FRENCH, 0x0B, ALTGR), Some('@'));
        assert_eq!(FRENCH.typed(0x1A, PLAIN), Some(Typed::Dead('^')));
        assert_eq!(FRENCH.typed(0x1A, SHIFT), Some(Typed::Dead('¨')));
        assert_eq!(FRENCH.typed(0x03, ALTGR), Some(Typed::Dead('~')));
        assert_eq!(ch(&FRENCH, 0x29, SHIFT), None);
        assert_eq!(FRENCH.decimal(), '.');
    }

    #[test]
    fn spanish_has_enye_cedilla_and_its_dead_accents() {
        // #693: KBDSP.
        assert_eq!(ch(&SPANISH, 0x27, PLAIN), Some('ñ'));
        assert_eq!(ch(&SPANISH, 0x27, CAPS), Some('Ñ'));
        assert_eq!(SPANISH.virtual_key(0x27), Some(0xC0));
        assert_eq!(ch(&SPANISH, 0x2B, PLAIN), Some('ç'));
        assert_eq!(ch(&SPANISH, 0x0D, SHIFT), Some('¿'));
        assert_eq!(ch(&SPANISH, 0x03, ALTGR), Some('@'));
        assert_eq!(ch(&SPANISH, 0x06, ALTGR), Some('€'));
        assert_eq!(SPANISH.typed(0x28, PLAIN), Some(Typed::Dead('´')));
        assert_eq!(SPANISH.typed(0x28, SHIFT), Some(Typed::Dead('¨')));
        assert_eq!(SPANISH.typed(0x1A, PLAIN), Some(Typed::Dead('`')));
        assert_eq!(SPANISH.typed(0x1A, SHIFT), Some(Typed::Dead('^')));
        assert_eq!(SPANISH.typed(0x05, ALTGR), Some(Typed::Dead('~')));
        assert_eq!(SPANISH.compose('´', 'a'), Some('á'));
        assert_eq!(SPANISH.compose('~', 'n'), Some('ñ'));
        assert_eq!(SPANISH.compose('¨', 'u'), Some('ü'));
        assert_eq!(SPANISH.compose('´', 'x'), None);
        assert_eq!(SPANISH.decimal(), '.');
    }

    #[test]
    fn italian_has_accented_vowels_and_no_dead_keys() {
        assert_eq!(ch(&ITALIAN, 0x1A, PLAIN), Some('è'));
        assert_eq!(ch(&ITALIAN, 0x1A, SHIFT), Some('é'));
        assert_eq!(ch(&ITALIAN, 0x27, PLAIN), Some('ò'));
        assert_eq!(ch(&ITALIAN, 0x27, ALTGR), Some('@'));
        assert_eq!(ch(&ITALIAN, 0x28, ALTGR), Some('#'));
        assert_eq!(ch(&ITALIAN, 0x1A, SHIFT_ALTGR), Some('{'));
        assert_eq!(ch(&ITALIAN, 0x0D, PLAIN), Some('ì'));
        assert_eq!(ch(&ITALIAN, 0x27, CAPS), Some('ò'), "no Caps Lock on the accented keys");
        assert!(ITALIAN.table.dead.is_empty());
        assert!(ITALIAN.table.keys.iter().all(|k| k.dead == 0));
    }

    #[test]
    fn swiss_layouts_are_qwertz_and_caps_lock_has_its_own_capitals() {
        // KBDSG: ü, Shift is è, Caps Lock Ü (SGCAPS), Caps+Shift È.
        assert_eq!(ch(&SWISS_GERMAN, 0x15, PLAIN), Some('z'));
        assert_eq!(ch(&SWISS_GERMAN, 0x1A, PLAIN), Some('ü'));
        assert_eq!(ch(&SWISS_GERMAN, 0x1A, SHIFT), Some('è'));
        assert_eq!(ch(&SWISS_GERMAN, 0x1A, CAPS), Some('Ü'));
        assert_eq!(ch(&SWISS_GERMAN, 0x1A, SHIFT_CAPS), Some('È'));
        assert_eq!(ch(&SWISS_GERMAN, 0x1A, ALTGR), Some('['));
        assert_eq!(ch(&SWISS_GERMAN, 0x03, ALTGR), Some('@'));
        assert_eq!(SWISS_GERMAN.typed(0x0D, PLAIN), Some(Typed::Dead('^')));
        assert_eq!(SWISS_GERMAN.typed(0x0D, ALTGR), Some(Typed::Dead('~')));
        assert_eq!(SWISS_GERMAN.typed(0x1B, PLAIN), Some(Typed::Dead('¨')));
        assert_eq!(SWISS_GERMAN.virtual_key(0x1A), Some(0xBA));
        // KBDSF: the same keys, French first.
        assert_eq!(ch(&SWISS_FRENCH, 0x1A, PLAIN), Some('è'));
        assert_eq!(ch(&SWISS_FRENCH, 0x1A, SHIFT), Some('ü'));
        assert_eq!(ch(&SWISS_FRENCH, 0x1A, CAPS), Some('è'), "no SGCAPS in Swiss French");
        assert_eq!(ch(&SWISS_FRENCH, 0x27, PLAIN), Some('é'));
        assert_eq!(SWISS_FRENCH.compose('^', 'e'), Some('ê'));
    }

    #[test]
    fn nordic_layouts_have_their_letters_and_dead_keys() {
        for layout in [&DANISH, &NORWEGIAN, &SWEDISH, &FINNISH] {
            assert_eq!(ch(layout, 0x1A, PLAIN), Some('å'), "{}", layout.name);
            assert_eq!(ch(layout, 0x1A, CAPS), Some('Å'));
            assert_eq!(layout.virtual_key(0x1A), Some(0xDD));
            assert_eq!(layout.typed(0x1B, PLAIN), Some(Typed::Dead('¨')));
            assert_eq!(layout.typed(0x1B, ALTGR), Some(Typed::Dead('~')));
            assert_eq!(ch(layout, 0x03, ALTGR), Some('@'));
            assert_eq!(layout.compose('¨', 'o'), Some('ö'));
            assert_eq!(layout.decimal(), ',');
        }
        assert_eq!((ch(&DANISH, 0x27, PLAIN), ch(&DANISH, 0x28, PLAIN)), (Some('æ'), Some('ø')));
        assert_eq!((ch(&NORWEGIAN, 0x27, PLAIN), ch(&NORWEGIAN, 0x28, PLAIN)), (Some('ø'), Some('æ')));
        assert_eq!((ch(&SWEDISH, 0x27, PLAIN), ch(&SWEDISH, 0x28, PLAIN)), (Some('ö'), Some('ä')));
        assert_eq!((ch(&FINNISH, 0x27, PLAIN), ch(&FINNISH, 0x28, PLAIN)), (Some('ö'), Some('ä')));
        assert_eq!(DANISH.typed(0x0D, PLAIN), Some(Typed::Dead('´')));
        assert_eq!(NORWEGIAN.typed(0x0D, PLAIN), Some(Typed::Char('\\')));
        assert_eq!(NORWEGIAN.typed(0x0D, ALTGR), Some(Typed::Dead('´')));
        assert_eq!(ch(&SWEDISH, 0x0C, ALTGR), Some('\\'));
        assert_eq!(ch(&SWEDISH, 0x56, ALTGR), Some('|'));
    }

    #[test]
    fn czech_types_its_letters_on_the_digits_row_with_caps_lock_capitals() {
        // KBDCZ: ě š č ř ž ý á í é where US has 2-0, Shift the digits;
        // Caps Lock makes them capitals (SGCAPS), Caps+Shift still digits.
        let row = [(0x03, 'ě', 'Ě', '2'), (0x04, 'š', 'Š', '3'), (0x05, 'č', 'Č', '4'), (0x06, 'ř', 'Ř', '5'), (0x07, 'ž', 'Ž', '6'), (0x08, 'ý', 'Ý', '7'), (0x09, 'á', 'Á', '8'), (0x0A, 'í', 'Í', '9'), (0x0B, 'é', 'É', '0')];
        for (scan, small, capital, digit) in row {
            assert_eq!(ch(&CZECH, scan, PLAIN), Some(small));
            assert_eq!(ch(&CZECH, scan, CAPS), Some(capital));
            assert_eq!(ch(&CZECH, scan, SHIFT), Some(digit));
            assert_eq!(ch(&CZECH, scan, SHIFT_CAPS), Some(digit));
            assert_eq!(CZECH.virtual_key(scan), Some(u32::from(digit)));
        }
        assert_eq!(ch(&CZECH, 0x15, PLAIN), Some('z'), "QWERTZ");
        assert_eq!(ch(&CZECH, 0x27, PLAIN), Some('ů'));
        assert_eq!(ch(&CZECH, 0x1A, PLAIN), Some('ú'));
        assert_eq!(ch(&CZECH, 0x02, PLAIN), Some('+'));
        assert_eq!(ch(&CZECH, 0x10, ALTGR), Some('\\'));
        assert_eq!(ch(&CZECH, 0x2F, ALTGR), Some('@'));
        assert_eq!(CZECH.typed(0x0D, PLAIN), Some(Typed::Dead('´')));
        assert_eq!(CZECH.typed(0x0D, SHIFT), Some(Typed::Dead('ˇ')));
        assert_eq!(CZECH.compose('ˇ', 'c'), Some('č'));
        assert_eq!(CZECH.compose('ˇ', 'D'), Some('Ď'));
        assert_eq!(CZECH.compose('´', 'o'), Some('ó'));
        assert_eq!(CZECH.compose('°', 'u'), Some('ů'));
        assert_eq!(CZECH.charset, 238);
        assert_eq!(CZECH.decimal(), ',');
    }

    #[test]
    fn hungarian_has_double_acute_letters_and_zero_left_of_one() {
        assert_eq!(ch(&HUNGARIAN, 0x15, PLAIN), Some('z'));
        assert_eq!(ch(&HUNGARIAN, 0x1A, PLAIN), Some('ő'));
        assert_eq!(ch(&HUNGARIAN, 0x2B, PLAIN), Some('ű'));
        assert_eq!(ch(&HUNGARIAN, 0x0B, PLAIN), Some('ö'));
        assert_eq!(ch(&HUNGARIAN, 0x56, CAPS), Some('Í'));
        assert_eq!(ch(&HUNGARIAN, 0x29, PLAIN), Some('0'));
        assert_eq!(HUNGARIAN.virtual_key(0x29), Some(0x30), "0 is where US has `");
        assert_eq!(HUNGARIAN.virtual_key(0x0B), Some(0xC0));
        assert_eq!(HUNGARIAN.typed(0x0B, ALTGR), Some(Typed::Dead('˝')));
        assert_eq!(HUNGARIAN.compose('˝', 'o'), Some('ő'));
        assert_eq!(ch(&HUNGARIAN, 0x10, ALTGR), Some('\\'));
    }

    #[test]
    fn polish_214_is_the_typists_qwertz() {
        assert_eq!(ch(&POLISH_214, 0x15, PLAIN), Some('z'));
        assert_eq!(ch(&POLISH_214, 0x1A, PLAIN), Some('ż'));
        assert_eq!(ch(&POLISH_214, 0x1A, SHIFT), Some('ń'));
        assert_eq!(ch(&POLISH_214, 0x27, PLAIN), Some('ł'));
        assert_eq!(ch(&POLISH_214, 0x27, CAPS), Some('Ł'));
        assert_eq!(ch(&POLISH_214, 0x28, PLAIN), Some('ą'));
        assert_eq!(ch(&POLISH_214, 0x28, SHIFT), Some('ę'));
        assert_eq!(ch(&POLISH_214, 0x2B, SHIFT), Some('ź'));
        assert_eq!(POLISH_214.typed(0x29, PLAIN), Some(Typed::Dead('˛')));
        assert_eq!(POLISH_214.compose('˛', 'a'), Some('ą'));
        assert_eq!(POLISH_214.virtual_key(0x1A), Some(0xDB));
        assert_eq!(POLISH_214.decimal(), ',');
    }

    #[test]
    fn russian_types_cyrillic_on_latin_virtual_keys() {
        assert_eq!(ch(&RUSSIAN, 0x10, PLAIN), Some('й'));
        assert_eq!(ch(&RUSSIAN, 0x10, CAPS), Some('Й'));
        assert_eq!(RUSSIAN.virtual_key(0x10), Some(0x51), "Й is VK_Q");
        assert_eq!(ch(&RUSSIAN, 0x2C, SHIFT), Some('Я'));
        assert_eq!(ch(&RUSSIAN, 0x29, PLAIN), Some('ё'));
        assert_eq!(ch(&RUSSIAN, 0x33, PLAIN), Some('б'));
        assert_eq!(RUSSIAN.virtual_key(0x33), Some(0xBC));
        assert_eq!(ch(&RUSSIAN, 0x35, PLAIN), Some('.'));
        assert_eq!(ch(&RUSSIAN, 0x04, SHIFT), Some('№'));
        assert_eq!(ch(&RUSSIAN, 0x09, ALTGR), Some('₽'));
        assert_eq!(RUSSIAN.find('ж'), Some((0x27, PLAIN)));
        assert_eq!(RUSSIAN.charset, 204);
    }

    #[test]
    fn us_international_has_dead_quotes() {
        assert_eq!(US_INTERNATIONAL.typed(0x28, PLAIN), Some(Typed::Dead('\'')));
        assert_eq!(US_INTERNATIONAL.typed(0x28, SHIFT), Some(Typed::Dead('"')));
        assert_eq!(US_INTERNATIONAL.typed(0x29, PLAIN), Some(Typed::Dead('`')));
        assert_eq!(US_INTERNATIONAL.typed(0x29, SHIFT), Some(Typed::Dead('~')));
        assert_eq!(US_INTERNATIONAL.typed(0x07, SHIFT), Some(Typed::Dead('^')));
        assert_eq!(US_INTERNATIONAL.compose('\'', 'e'), Some('é'));
        assert_eq!(US_INTERNATIONAL.compose('\'', 'c'), Some('ç'));
        assert_eq!(US_INTERNATIONAL.compose('"', 'u'), Some('ü'));
        assert_eq!(US_INTERNATIONAL.compose('\'', ' '), Some('\''));
        assert_eq!(US_INTERNATIONAL.compose('\'', 's'), None, "both: 's");
        assert_eq!(ch(&US_INTERNATIONAL, 0x1E, ALTGR), Some('á'));
        assert_eq!(ch(&US_INTERNATIONAL, 0x1F, ALTGR), Some('ß'));
        assert_eq!(ch(&US_INTERNATIONAL, 0x2C, PLAIN), Some('z'));
    }

    #[test]
    fn dead_keys_compose_as_each_layout_has_it() {
        assert_eq!(FRENCH.compose('^', 'e'), Some('ê'));
        assert_eq!(GERMAN.compose('´', 'E'), Some('É'));
        assert_eq!(FRENCH.compose('¨', 'u'), Some('ü'));
        assert_eq!(FRENCH.compose('~', 'n'), Some('ñ'));
        assert_eq!(GERMAN.compose('`', 'a'), Some('à'));
        assert_eq!(GERMAN.compose('^', ' '), Some('^'));
        assert_eq!(GERMAN.compose('^', 'x'), None);
        assert_eq!(US.compose('^', 'e'), None, "US has no dead keys");
        // Every dead key a layout has has its table, and composes with
        // Space (into its accent, or as the layout says: Swiss French ¨ is ").
        assert_eq!(SWISS_FRENCH.compose('¨', ' '), Some('"'));
        assert_eq!(SWISS_GERMAN.compose('¨', ' '), Some('¨'));
        for layout in LAYOUTS {
            for key in layout.table.keys {
                for (at, c) in key.chars.iter().chain(&key.sg).enumerate() {
                    if key.dead & 1 << at != 0 {
                        assert!(layout.compose(*c, ' ').is_some(), "{} {c}", layout.name);
                    }
                }
            }
        }
    }

    #[test]
    fn every_layout_types_each_of_its_keys_and_finds_it_back() {
        // #693: the round trip VkKeyScanEx and ToUnicodeEx rely on, for
        // every key and level of every layout.
        let levels = [PLAIN, SHIFT, ALTGR, SHIFT_ALTGR];
        for layout in LAYOUTS {
            for key in layout.table.keys {
                assert_eq!(layout.virtual_key(key.scan), Some(u32::from(key.vk)), "{} {:#x}", layout.name, key.scan);
                assert_eq!(layout.scan_of(u32::from(key.vk)), Some(key.scan), "{} vk {:#x}", layout.name, key.vk);
                for level in levels {
                    let Some(c) = ch(layout, key.scan, level) else { continue };
                    let (found, at) = layout.find(c).unwrap_or_else(|| panic!("{} {c}", layout.name));
                    assert_eq!(ch(layout, found, at), Some(c));
                }
            }
            // Every letter has its key, and no two keys share a virtual key.
            for vk in 0x41..=0x5A {
                assert!(layout.scan_of(vk).is_some(), "{} has {}", layout.name, vk as u8 as char);
            }
            for (i, a) in layout.table.keys.iter().enumerate() {
                assert!(layout.table.keys[i + 1..].iter().all(|b| b.vk != a.vk && b.scan != a.scan), "{} {:#x}", layout.name, a.scan);
            }
            assert_eq!(layout.virtual_key(0x39), Some(0x20));
            assert!(layout.altgr || layout.table.keys.iter().all(|k| k.chars[2] == '\0' && k.chars[3] == '\0'));
        }
    }

    #[test]
    fn key_names_are_in_the_layouts_language() {
        // #701: named in the layout's language, as Windows does (OTW's own
        // names, scripts/kbdkeynames.py).
        assert_eq!(GERMAN.key_name(0x1D, false), Some("Strg"));
        assert_eq!(GERMAN.key_name(0x2A, false), Some("Umschalt"));
        assert_eq!(GERMAN.key_name(0x1C, false), Some("Eingabe"));
        assert_eq!(GERMAN.key_name(0x53, true), Some("Entf"), "an extended key");
        assert_eq!(GERMAN.key_name(0x49, true), Some("Bild auf"));
        assert_eq!(GERMAN.key_name(0x38, true), Some("Alt Gr"), "AltGr where the layout has it");
        assert_eq!(GERMAN.key_name(0x53, false), Some("Ziffernblock ,"), "the keypad's decimal key types ','");
        assert_eq!(GERMAN.dead_key_name('´'), Some("Akut-Akzent"));
        assert_eq!(GERMAN.dead_key_name('^'), Some("Zirkumflex-Akzent"));
        assert_eq!(GERMAN.dead_key_name('`'), Some("Gravis-Akzent"));
        assert_eq!(FRENCH.key_name(0x2A, false), Some("Maj"));
        assert_eq!(FRENCH.key_name(0x1C, false), Some("Entrée"));
        assert_eq!(FRENCH.dead_key_name('¨'), Some("Tréma"));
        assert_eq!(US.key_name(0x1D, false), Some("Ctrl"));
        assert_eq!(US.key_name(0x53, true), Some("Delete"));
        assert_eq!(US.key_name(0x38, true), Some("Right Alt"), "no AltGr");
        assert_eq!(US.key_name(0x53, false), Some("Keypad ."));
        assert_eq!(US.key_name(0x1E, false), None, "A is named by its character");
        assert_eq!(US.dead_key_name('´'), None, "US has no dead keys");
        assert_eq!(RUSSIAN.key_name(0x1D, false), Some("Ctrl"), "Russian's names are English, as Windows has them");
        assert_eq!(POLISH.dead_key_name('~'), Some("Tylda"));
        assert_eq!(HUNGARIAN.dead_key_name('˝'), Some("Double acute accent"));
        for layout in LAYOUTS {
            assert!(layout.key_name(0x01, false).is_some(), "{} names Esc", layout.name);
            assert!(layout.key_name(0x3B, false).is_some(), "{} names F1", layout.name);
            // Every dead key has a name.
            for &(accent, _) in layout.table.dead {
                assert!(layout.dead_key_name(accent).is_some(), "{} names its dead {accent}", layout.name);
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
        assert_eq!((CZECH.code_page(), HUNGARIAN.code_page(), RUSSIAN.code_page()), (1250, 1250, 1251));
        assert_eq!(RUSSIAN.ansi_char('ж' as u32), 0xE6);
        for layout in LAYOUTS {
            // WM_INPUTLANGCHANGE's character set is its code page's (#696).
            assert_eq!(layout.charset, crate::win32::unicode::charset_of_code_page(layout.code_page()), "{}", layout.name);
            // Every key it types has a byte or a best fit (both levels and
            // AltGr). (ẞ has neither in 1252, nor ₽ in 1251.)
            for key in layout.table.keys {
                for c in key.chars.into_iter().filter(|&c| c >= ' ' && c != '?' && c != 'ẞ' && c != '₽') {
                    assert_ne!(layout.ansi_char(c as u32), '?' as u32, "{} has a byte for {c}", layout.name);
                }
            }
        }
    }
}
