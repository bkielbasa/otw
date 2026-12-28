//! Whether keys can be the launcher's shortcut (#589): refused when they
//! are the shell's own (Win+V is clipboard history) or would be typed
//! (a letter alone, Shift and a letter); allowed after a warning when
//! programs use them (Ctrl+C copies, Alt+F opens a File menu, Ctrl+Alt+E
//! types "ę" or "€" with AltGr on many European keyboards).
//!
//! The launcher's shortcut is taken before any program sees the keys, so
//! the user is told what they lose before they lose it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::model::Hotkey;

/// What choosing a shortcut would do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing else uses it.
    Free,
    /// Programs use it; it can be chosen anyway (the reason).
    Warn(String),
    /// It cannot be the shortcut (the reason).
    Refuse(String),
}

/// The shell's own shortcuts with a character key: Windows logo key
/// shortcuts, taken before the launcher's would be.
const SHELL: &[(bool, bool, char, &str)] = &[
    // (shift, alt, key, what it does), all with the Windows logo key.
    (false, false, 'a', "opens quick settings"),
    (false, false, 'b', "goes to the notification area"),
    (false, false, 'n', "opens the notification centre"),
    (false, false, 'r', "opens Run"),
    (false, false, 'v', "opens clipboard history"),
    (true, false, 'v', "goes to the notices shown"),
    (true, false, 's', "takes a screenshot"),
    (false, true, 'd', "opens the calendar"),
];

/// The keys AltGr (Ctrl+Alt) types with on common European layouts:
/// Polish (ą ć ę ł ń ó ś ź ż €), German (@ € µ ² ³ { [ ] }), French and
/// Spanish (the digits' signs).
const ALTGR: &str = "acelnosxzuqm1234567890";

/// What programs do with Ctrl and a letter, the common ones.
fn ctrl_letter(key: char) -> Option<&'static str> {
    Some(match key {
        'a' => "select everything",
        'c' => "copy",
        'v' => "paste",
        'x' => "cut",
        'z' => "undo",
        'y' => "redo",
        's' => "save",
        'o' => "open a file",
        'n' => "make a new document",
        'p' => "print",
        'f' => "find",
        'h' => "replace",
        'w' => "close a tab or a document",
        't' => "open a new tab",
        'q' => "quit",
        'r' => "reload a page",
        'l' => "go to the address bar",
        'b' => "make text bold",
        'i' => "make text italic",
        'u' => "underline text",
        'k' => "insert a link",
        'e' => "centre text or search",
        'g' => "find the next match",
        'd' => "bookmark a page",
        'j' => "show downloads",
        _ => return None,
    })
}

/// Whether `hotkey` can be the launcher's shortcut, and what it would
/// take from programs.
pub fn check(hotkey: Hotkey) -> Verdict {
    let Some(key) = hotkey.key else { return Verdict::Free };
    let label = hotkey.label();
    if !hotkey.ctrl && !hotkey.alt && !hotkey.logo {
        return Verdict::Refuse(format!("{label} is typed in every program: add Ctrl, Alt or the Windows logo key."));
    }
    if hotkey.logo && !hotkey.ctrl {
        if let Some((_, _, _, what)) = SHELL.iter().find(|(shift, alt, k, _)| *k == key && *shift == hotkey.shift && *alt == hotkey.alt) {
            return Verdict::Refuse(format!("{label} {what}: choose other keys."));
        }
    }
    let only = |ctrl: bool, alt: bool| hotkey.ctrl == ctrl && hotkey.alt == alt && !hotkey.logo;
    if only(true, false) && !hotkey.shift {
        if key == ' ' {
            return Verdict::Warn(String::from("Code editors use Ctrl+Space to complete what you type, and some input methods to switch languages: they would no longer get it."));
        }
        if let Some(what) = ctrl_letter(key) {
            return Verdict::Warn(format!("Programs use {label} to {what}: they would no longer get it."));
        }
        return Verdict::Warn(format!("Programs may use {label}: they would no longer get it."));
    }
    if only(false, true) && key != ' ' {
        if key.is_ascii_alphabetic() {
            return Verdict::Warn(format!("Programs open their menus with Alt and a letter (Alt+F for File): {label} would no longer reach them."));
        }
        return Verdict::Warn(format!("Programs may use {label}: they would no longer get it."));
    }
    if only(true, true) && ALTGR.contains(key) {
        return Verdict::Warn(format!("On keyboards with AltGr (Polish, German, French and others) {label} types a letter or a sign, such as ę or €: you could no longer type it."));
    }
    if only(true, false) && hotkey.shift && key != ' ' {
        return Verdict::Warn(format!("Programs may use {label}: they would no longer get it."));
    }
    Verdict::Free
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use super::super::super::{Key, Mods};

    fn keys(ctrl: bool, alt: bool, shift: bool, logo: bool, key: char) -> Hotkey {
        Hotkey::from_keys(Key::Char(key), Mods { ctrl, alt, shift, logo }).unwrap()
    }

    #[test]
    fn the_presets_are_free_but_ctrl_space() {
        assert_eq!(check(Hotkey::ALT_SPACE), Verdict::Free);
        assert_eq!(check(Hotkey::WIN_SPACE), Verdict::Free);
        assert_eq!(check(Hotkey::CTRL_ALT_SPACE), Verdict::Free);
        assert_eq!(check(Hotkey::OFF), Verdict::Free);
        assert!(matches!(check(Hotkey::CTRL_SPACE), Verdict::Warn(why) if why.contains("complete what you type")));
    }

    #[test]
    fn a_program_cannot_register_the_shells_own_shortcuts_as_hot_keys() {
        // RegisterHotKey refuses them (#2438): they stay the shell's.
        use crate::win32::hotkey::{shell_owns, MOD_ALT, MOD_SHIFT, MOD_WIN};
        for &(shift, alt, key, what) in SHELL {
            let mods = MOD_WIN | if shift { MOD_SHIFT } else { 0 } | if alt { MOD_ALT } else { 0 };
            assert!(shell_owns(mods, key.to_ascii_uppercase() as u32), "Win+{key} {what}");
        }
        // The launcher's own presets are a program's to take, as Windows
        // gives Alt+Space and Ctrl+Space; Win+Space is the layouts'.
        assert!(!shell_owns(MOD_ALT, 0x20));
        assert!(shell_owns(MOD_WIN, 0x20));
    }

    #[test]
    fn keys_that_are_typed_or_the_shells_own_are_refused() {
        assert!(matches!(check(keys(false, false, false, false, 'k')), Verdict::Refuse(why) if why.contains("typed in every program")));
        assert!(matches!(check(keys(false, false, true, false, ' ')), Verdict::Refuse(_)), "Shift+Space");
        assert_eq!(check(keys(false, false, false, true, 'v')), Verdict::Refuse(String::from("Win+V opens clipboard history: choose other keys.")));
        assert!(matches!(check(keys(false, false, true, true, 's')), Verdict::Refuse(why) if why.contains("screenshot")));
        assert!(matches!(check(keys(false, true, false, true, 'd')), Verdict::Refuse(_)), "Win+Alt+D");
        // Win+D is not the shell's: free.
        assert_eq!(check(keys(false, false, false, true, 'd')), Verdict::Free);
        assert_eq!(check(keys(false, false, false, true, 'k')), Verdict::Free);
    }

    #[test]
    fn keys_programs_use_are_warned_about() {
        assert_eq!(check(keys(true, false, false, false, 'c')), Verdict::Warn(String::from("Programs use Ctrl+C to copy: they would no longer get it.")));
        assert!(matches!(check(keys(true, false, false, false, 'm')), Verdict::Warn(why) if why.starts_with("Programs may use Ctrl+M")));
        assert!(matches!(check(keys(false, true, false, false, 'f')), Verdict::Warn(why) if why.contains("menus")));
        assert!(matches!(check(keys(true, true, false, false, 'e')), Verdict::Warn(why) if why.contains("AltGr")));
        assert!(matches!(check(keys(true, false, true, false, 'p')), Verdict::Warn(_)));
        assert_eq!(check(keys(true, true, true, false, 'k')), Verdict::Free, "three modifiers: nobody's");
        assert_eq!(check(keys(true, true, false, false, 'k')), Verdict::Free, "AltGr+K types nothing on those layouts");
        assert!(matches!(check(keys(true, true, false, false, '7')), Verdict::Warn(_)), "AltGr+7 is {{ in German");
        assert_eq!(check(keys(true, false, true, false, ' ')), Verdict::Free);
    }
}
