//! The test bridge's side of the shell (#1787): while the kernel's bridge
//! is on (`\EFI\OTW\BRIDGE.TXT`), an icon in the notification area says
//! so, and a program the developer asks for starts as Run starts what the
//! logged-on user types: unelevated, and a program that needs an
//! administrator asks at the machine first (UAC), never over the
//! network.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::icons::{self, Builtin};
use super::{Shell, TRAY_SLOT};
use crate::win32::gfx::Rect;
use crate::win32::user::Painter;

/// The icon's tip.
pub const TIP: &str = "Test bridge is on: this computer can be controlled from the local network";
/// What `hover_target` names the icon by.
pub const TRAY_HOVER: usize = usize::MAX - 31;

impl Shell {
    /// The kernel's test bridge is on (its icon shows) or off.
    pub fn set_test_bridge(&mut self, on: bool) {
        self.test_bridge = on;
    }

    /// Whether the bridge's icon shows (on the desktop, while it is on).
    pub(super) fn bridge_icon(&self) -> bool {
        self.test_bridge && self.login.is_none()
    }

    /// The bridge's icon: the last of OTW's own, before the programs'.
    pub(super) fn bridge_icon_rect(&self) -> Option<Rect> {
        if !self.bridge_icon() {
            return None;
        }
        let tray = self.tray_rect();
        let slot = self.chevron_slots() + self.own_tray_icons() - 1;
        Some(Rect::sized(tray.left + 6 + slot * TRAY_SLOT, tray.top + (tray.height() - 16) / 2, 16, 16))
    }

    pub(super) fn paint_bridge_icon(&self, p: &mut Painter<'_>) {
        if let Some(rect) = self.bridge_icon_rect() {
            icons::draw(p, &icons::builtin(Builtin::Computer), rect.left, rect.top, 16, false);
        }
    }

    /// Run `line` for the bridge, as the Run dialog runs what the user
    /// types (without its dialog): only with someone logged on and at the
    /// desktop.
    pub fn run_from_bridge(&mut self, line: &str) -> Result<(), &'static str> {
        if self.user.is_none() || self.login.is_some() {
            return Err("nobody is logged on at the desktop");
        }
        self.run_command(line, false);
        Ok(())
    }
}
