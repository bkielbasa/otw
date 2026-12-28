//! The screenshots' two choices in Settings (#2442), and which key takes
//! what.
//!
//! - **Save screenshots** (on): a picture taken is also a PNG file in
//!   Pictures\Screenshots. Off, it is on the clipboard only, as Windows'
//!   Print Screen leaves it. The overlay's "Then edit" saves it whatever
//!   this says: the markup window edits a file.
//! - **Print Screen opens the capture bar** (on, Windows 11's "Use the
//!   Print screen key to open screen capture"): off, Print Screen takes
//!   the whole screen at once, as it did before Windows 11.
//!
//! Alt+Print Screen is always the window in use, Win+Print Screen every
//! screen, Win+Shift+S the overlay.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::After;
use crate::shell::{Key, Mods};

/// The choices, kept under the user's `Software\OTW\Screenshots` as the
/// value `Settings`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prefs {
    /// A screenshot is saved in Pictures\Screenshots too.
    pub save: bool,
    /// Print Screen alone opens the overlay (else: the whole screen at
    /// once).
    pub overlay: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { save: true, overlay: true }
    }
}

impl Prefs {
    pub fn to_text(self) -> String {
        format!("save={} overlay={}", self.save as u8, self.overlay as u8)
    }

    /// As kept; what is missing or not understood is the default.
    pub fn parse(text: &str) -> Self {
        let mut prefs = Self::default();
        for word in text.split_whitespace() {
            match word.split_once('=') {
                Some(("save", value)) => prefs.save = value != "0",
                Some(("overlay", value)) => prefs.overlay = value != "0",
                _ => {}
            }
        }
        prefs
    }
}

/// What a key takes, if it is one of the screenshot keys: Print Screen
/// (the overlay, or the whole screen at once), Alt+Print Screen (the
/// window in use), Win+Print Screen (every screen), Win+Shift+S (the
/// overlay).
pub fn key_takes(key: Key, mods: Mods, prefs: Prefs) -> Option<After> {
    match key {
        Key::PrintScreen if mods.alt => Some(After::ActiveWindow),
        Key::PrintScreen if mods.logo => Some(After::AllScreens),
        Key::PrintScreen if prefs.overlay => Some(After::Pick(None)),
        Key::PrintScreen => Some(After::AllScreens),
        Key::Char('s' | 'S') if mods.logo && mods.shift => Some(After::Pick(None)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn the_choices_are_kept_as_text_and_what_is_missing_is_the_default() {
        assert_eq!(Prefs::default(), Prefs { save: true, overlay: true });
        for save in [false, true] {
            for overlay in [false, true] {
                let prefs = Prefs { save, overlay };
                assert_eq!(Prefs::parse(&prefs.to_text()), prefs);
            }
        }
        assert_eq!(Prefs::parse(""), Prefs::default());
        assert_eq!(Prefs::parse("save=0"), Prefs { save: false, overlay: true });
        assert_eq!(Prefs::parse("overlay=0 later=7 junk"), Prefs { save: true, overlay: false });
    }

    #[test]
    fn each_screenshot_key_takes_its_part_and_other_keys_none() {
        let none = Mods::default();
        let alt = Mods { alt: true, ..none };
        let logo = Mods { logo: true, ..none };
        let logo_shift = Mods { logo: true, shift: true, ..none };
        let on = Prefs::default();
        let at_once = Prefs { overlay: false, ..on };
        assert_eq!(key_takes(Key::PrintScreen, none, on), Some(After::Pick(None)));
        assert_eq!(key_takes(Key::PrintScreen, none, at_once), Some(After::AllScreens), "the whole screen at once");
        for prefs in [on, at_once] {
            assert_eq!(key_takes(Key::PrintScreen, alt, prefs), Some(After::ActiveWindow));
            assert_eq!(key_takes(Key::PrintScreen, logo, prefs), Some(After::AllScreens));
            assert_eq!(key_takes(Key::Char('s'), logo_shift, prefs), Some(After::Pick(None)));
            assert_eq!(key_takes(Key::Char('S'), logo_shift, prefs), Some(After::Pick(None)));
            assert_eq!(key_takes(Key::Char('s'), logo, prefs), None, "Win+S is not a screenshot");
            assert_eq!(key_takes(Key::Char('s'), none, prefs), None);
            assert_eq!(key_takes(Key::Escape, logo_shift, prefs), None);
        }
    }
}
