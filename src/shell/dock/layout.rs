//! Where the taskbar's square buttons go (#1797): the Menu button and one
//! button per program, centred as a group or from the left, never under
//! the notification area; when they do not all fit, the last place shows
//! a chevron holding the rest (they never shrink below square).
//!
//! Pure geometry: the painting, the hit tests and the keyboard all use the
//! one [`Layout`] this makes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::shell::panel::Scale;
use crate::win32::gfx::Rect;

/// A button's side at 100 %: 40 in the 48-high taskbar (#1816).
pub const SIDE: i32 = 40;
/// Room between two buttons at 100 %.
pub const GAP: i32 = 4;
/// Room kept free at the screen's left edge, and before the notification
/// area, at 100 %.
pub const EDGE: i32 = 6;

/// What the buttons are laid out in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bar {
    pub screen_width: i32,
    /// The taskbar's top and height on the screen.
    pub top: i32,
    pub height: i32,
    /// Where the notification area begins: the buttons end before it.
    pub tray_left: i32,
    pub scale: Scale,
    pub centred: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    /// The Menu button.
    pub menu: Rect,
    /// The programs' buttons that show, in order: button `i` is program
    /// `i`.
    pub buttons: Vec<Rect>,
    /// The chevron holding the programs from `buttons.len()` on, when they
    /// did not all fit.
    pub chevron: Option<Rect>,
}

impl Layout {
    /// How many programs wait behind the chevron, of `count`.
    pub fn hidden(&self, count: usize) -> usize {
        count.saturating_sub(self.buttons.len())
    }

    /// The program button at a point.
    pub fn button_at(&self, x: i32, y: i32) -> Option<usize> {
        self.buttons.iter().position(|r| r.contains(x, y))
    }
}

/// The layout of the Menu button and `count` programs' buttons.
pub fn layout(bar: Bar, count: usize) -> Layout {
    let s = bar.scale;
    let side = s.px(SIDE).min(bar.height);
    let gap = s.px(GAP);
    let top = bar.top + (bar.height - side) / 2;
    let edge = s.px(EDGE);
    let room = (bar.tray_left - edge - edge).max(side);
    // Places for buttons: the Menu button's, then the programs' (one of
    // them the chevron's when they do not all fit).
    let places = ((room + gap) / (side + gap)).max(1) as usize;
    let wanted = count + 1;
    let (shown, chevron) = if wanted <= places { (count, false) } else { (places.saturating_sub(2), true) };
    let used = shown + 1 + usize::from(chevron);
    let width = used as i32 * side + (used as i32 - 1) * gap;
    let left = if bar.centred {
        // Centred on the screen, unless that would run under the
        // notification area: then as far right as it may go.
        ((bar.screen_width - width) / 2).min(bar.tray_left - edge - width).max(edge)
    } else {
        edge
    };
    let at = |n: usize| Rect::sized(left + n as i32 * (side + gap), top, side, side);
    Layout {
        menu: at(0),
        buttons: (0..shown).map(|n| at(n + 1)).collect(),
        chevron: chevron.then(|| at(shown + 1)),
    }
}
