//! The quick settings' Accessibility page (#553): switches that act at
//! once, each with a line saying what it does. What they switch is
//! `win32::access` (what programs see, kept where Windows keeps it); the
//! shell follows too: high contrast is its palette, reduce motion makes
//! night light change at once, sticky keys are the desktop's
//! (`keymap::Sticky`), and notices stay as long as asked.
//!
//! Only switches whose feature OTW has are shown (no switch that does
//! nothing): the magnifier (#1049) and larger text (#1050) are to come.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::panel::{self, Item, Role, TEXT};
use super::quick::{Access, Id, Quick};
use crate::win32::access::MESSAGE_SECONDS;
use crate::win32::gfx::Rect;

/// How long notices stay with "show notifications for longer" on (one of
/// the choices of Settings' Notifications page).
pub const LONGER_SECONDS: u32 = 30;

/// A switch on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    HighContrast,
    StickyKeys,
    ReduceMotion,
    LongerNotices,
}

impl Switch {
    /// The switches, in the page's order.
    pub const ALL: [Switch; 4] = [Switch::HighContrast, Switch::StickyKeys, Switch::ReduceMotion, Switch::LongerNotices];

    pub fn name(self) -> &'static str {
        match self {
            Self::HighContrast => "High contrast",
            Self::StickyKeys => "Sticky keys",
            Self::ReduceMotion => "Reduce motion",
            Self::LongerNotices => "Show notifications for longer",
        }
    }

    /// What it does, in a line under it.
    pub fn hint(self, access: &Access) -> String {
        match self {
            Self::HighContrast => "White text on black, in the shell and in programs.".into(),
            Self::StickyKeys => "Shift, Ctrl, Alt and the Windows logo key stay pressed until the next key. Press one twice to lock it.".into(),
            Self::ReduceMotion => "No animations: night light and programs change at once.".into(),
            Self::LongerNotices if self.on(access) => format!("Notifications stay {} seconds.", access.message_seconds),
            Self::LongerNotices => format!("Notifications stay {LONGER_SECONDS} seconds instead of {}.", access.message_seconds),
        }
    }

    pub fn on(self, access: &Access) -> bool {
        match self {
            Self::HighContrast => access.high_contrast_on(),
            Self::StickyKeys => access.sticky_keys_on(),
            Self::ReduceMotion => !access.animation,
            Self::LongerNotices => access.message_seconds > MESSAGE_SECONDS,
        }
    }

    /// The settings with this switch the other way.
    pub fn toggled(self, access: Access) -> Access {
        let on = !self.on(&access);
        match self {
            Self::HighContrast => access.with_high_contrast(on),
            Self::StickyKeys => access.with_sticky_keys(on),
            Self::ReduceMotion => Access { animation: !on, ..access },
            Self::LongerNotices => Access { message_seconds: if on { LONGER_SECONDS } else { MESSAGE_SECONDS }, ..access },
        }
    }
}

/// The Accessibility tile's state: "Off", the one switch on, or how many.
pub fn summary(access: &Access) -> String {
    let on: Vec<Switch> = Switch::ALL.into_iter().filter(|s| s.on(access)).collect();
    match on.as_slice() {
        [] => "Off".into(),
        [one] => one.name().into(),
        many => format!("{} on", many.len()),
    }
}

impl Quick {
    /// The page's items below its header: each switch and its line.
    /// Returns the bottom.
    pub(super) fn access_page(&self, items: &mut Vec<Item<Id>>, text: &mut impl FnMut(&mut Vec<Item<Id>>, Rect, String, String), left: i32, right: i32, mut y: i32) -> i32 {
        let s = self.scale;
        let line = s.px(18);
        for switch in Switch::ALL {
            let state = if switch.on(&self.snap.access) { "On" } else { "Off" };
            items.push(Item::new(Id::Switch(switch), Rect::sized(left, y, right - left, s.px(36)), Role::Switch, switch.name(), state));
            y += s.px(36);
            let hint = switch.hint(&self.snap.access);
            let lines = panel::wrap(&hint, right - left - s.px(8), TEXT, s).len().max(1) as i32;
            text(items, Rect::sized(left + s.px(4), y, right - left - s.px(8), lines * line), hint, String::new());
            y += lines * line + s.px(10);
        }
        y
    }
}

// ── The shell's side ─────────────────────────────────────────────────────

impl super::Shell {
    /// The user's registry key (`HKEY_USERS\<SID>`).
    fn access_hkcu(&self) -> String {
        self.user.clone().unwrap_or_else(crate::win32::security::Token::legacy).hkcu().join("\\")
    }

    /// The user's settings, as they kept them (at log-on, and at the
    /// start).
    pub(super) fn load_access(&mut self) {
        crate::win32::access::load(&self.access_hkcu());
    }

    /// New settings (the Accessibility page, Settings' Notifications
    /// page): in use at once, kept as the user's, programs told (each
    /// program's frames follow high contrast when told, as they follow
    /// the look, `xmsg::take`).
    pub(super) fn set_access(&mut self, access: Access) {
        crate::win32::access::apply(&self.access_hkcu(), access);
    }

    /// A modifier went down with another key while sticky keys were on:
    /// they go off (SKF_TWOKEYSOFF, as Windows does), kept and told.
    pub fn sticky_keys_off(&mut self) {
        let access = crate::win32::access::current();
        if access.sticky_keys_on() && access.sticky_keys & crate::win32::access::SKF_TWOKEYSOFF != 0 {
            self.set_access(access.with_sticky_keys(false));
            self.refresh_panel();
        }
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
    fn each_switch_turns_its_setting_and_only_it() {
        let off = Access::default();
        assert_eq!(summary(&off), "Off");
        for switch in Switch::ALL {
            assert!(!switch.on(&off), "{switch:?} off by default");
            let on = switch.toggled(off);
            assert!(switch.on(&on), "{switch:?}");
            for other in Switch::ALL.into_iter().filter(|&o| o != switch) {
                assert!(!other.on(&on), "{switch:?} left {other:?} alone");
            }
            assert_eq!(summary(&on), switch.name());
            assert_eq!(switch.toggled(on), off, "{switch:?} back");
        }
        // What each is, as programs read it.
        assert_eq!(Switch::HighContrast.toggled(off).high_contrast, 0x7F, "HCF_HIGHCONTRASTON with the flags Windows starts with");
        assert_eq!(Switch::StickyKeys.toggled(off).sticky_keys, 0x1FF);
        assert!(!Switch::ReduceMotion.toggled(off).animation);
        assert_eq!(Switch::LongerNotices.toggled(off).message_seconds, LONGER_SECONDS);
        let two = Switch::StickyKeys.toggled(Switch::HighContrast.toggled(off));
        assert_eq!(summary(&two), "2 on");
        // A time chosen in Settings longer than Windows' 5 s is "longer";
        // turned off it is 5 s again.
        let chosen = Access { message_seconds: 7, ..off };
        assert!(Switch::LongerNotices.on(&chosen));
        assert_eq!(Switch::LongerNotices.toggled(chosen).message_seconds, 5);
        assert_eq!(Switch::LongerNotices.hint(&chosen), "Notifications stay 7 seconds.");
    }
}
