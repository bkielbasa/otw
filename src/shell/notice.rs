//! A program's notice: the balloon text it gives its notification-area
//! icon (`Shell_NotifyIcon`'s `NIF_INFO`, #556), shown as a small card
//! above the taskbar until it is clicked, dismissed or its time is up.
//! One at a time: a newer one takes the place of the one shown. (#499's
//! notification centre will keep them.)
//!
//! The desktop names each notice with a token and hears back how it went
//! ([`Shell::take_notice_events`]): shown, clicked, timed out (or
//! dismissed with the right button), or hidden (taken back, replaced, or
//! its icon went), which become `NIN_BALLOONSHOW`,
//! `NIN_BALLOONUSERCLICK`, `NIN_BALLOONTIMEOUT` and `NIN_BALLOONHIDE`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::time::{Duration, Instant};

use super::icons::{self, Bitmap, Builtin};
use super::{bytes, fit, updates, wrap, Button, PointerOutcome, Shell, TASKBAR_HEIGHT};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

/// How long a notice stays (Windows keeps a balloon 10 seconds unless
/// accessibility settings say longer).
pub const SECONDS: u64 = 10;

/// A program's notice.
#[derive(Clone, Debug)]
pub struct Notice {
    pub token: u64,
    pub title: String,
    pub text: String,
    /// Its program's icon.
    pub icon: Option<Bitmap>,
    /// When it was first shown.
    pub shown: Option<Instant>,
}

impl Notice {
    pub fn new(token: u64, title: &str, text: &str, icon: Option<Bitmap>) -> Self {
        Self { token, title: title.into(), text: text.into(), icon, shown: None }
    }
}

/// What became of a notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Shown,
    Clicked,
    /// Its time was up, or the user dismissed it.
    TimedOut,
    /// Taken back, replaced by another, or its icon went.
    Hidden,
}

/// Where a notice goes: the bottom right corner above the taskbar, above
/// the updates' toast when that is shown.
pub fn rect(screen: (i32, i32), toast: bool) -> Rect {
    let (w, h) = (360.min(screen.0 - 16), 74);
    let lift = if toast { updates::toast_rect(screen).height() + 8 } else { 0 };
    Rect::sized(screen.0 - w - 8, screen.1 - TASKBAR_HEIGHT - h - 8 - lift, w, h)
}

impl Shell {
    /// Show a program's notice (in place of the one shown).
    pub fn show_notice(&mut self, notice: Notice) {
        if let Some(old) = self.notice.take() {
            self.notice_events.push((old.token, Event::Hidden));
        }
        self.notice = Some(notice);
    }

    /// Take notice `token` away (its program took it back, or its icon
    /// went), if it is the one shown.
    pub fn hide_notice(&mut self, token: u64) -> bool {
        if self.notice.as_ref().is_some_and(|n| n.token == token) {
            self.notice = None;
            self.notice_events.push((token, Event::Hidden));
            return true;
        }
        false
    }

    /// The notice shown (or waiting to be), if any.
    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    /// What became of the notices since the last call.
    pub fn take_notice_events(&mut self) -> Vec<(u64, Event)> {
        std::mem::take(&mut self.notice_events)
    }

    fn notice_rect(&self) -> Rect {
        rect(self.screen, self.toast().is_some())
    }

    /// Time passed: a waiting notice shows (not over the log-on or a
    /// secure screen), a shown one goes when its time is up. Whether it
    /// changed.
    pub(super) fn tick_notice(&mut self, now: Instant) -> bool {
        let on_desktop = self.login.is_none() && !self.secure_shown();
        let Some(notice) = &mut self.notice else {
            return false;
        };
        match notice.shown {
            None if on_desktop => {
                notice.shown = Some(now);
                self.notice_events.push((notice.token, Event::Shown));
                true
            }
            Some(at) if now.saturating_duration_since(at) >= Duration::from_secs(SECONDS) => {
                self.notice_events.push((notice.token, Event::TimedOut));
                self.notice = None;
                true
            }
            _ => false,
        }
    }

    /// A press on the notice: the left button clicks it, the right one
    /// dismisses it.
    pub(super) fn notice_down(&mut self, x: i32, y: i32, button: Button) -> Option<PointerOutcome> {
        let shown = self.notice.as_ref().is_some_and(|n| n.shown.is_some());
        if !shown || !self.notice_rect().contains(x, y) {
            return None;
        }
        let notice = self.notice.take()?;
        let event = if button == Button::Left { Event::Clicked } else { Event::TimedOut };
        self.notice_events.push((notice.token, event));
        Some(PointerOutcome::Handled)
    }

    pub(super) fn paint_notice(&self, p: &mut Painter<'_>) {
        let Some(notice) = self.notice.as_ref().filter(|n| n.shown.is_some()) else {
            return;
        };
        let rect = self.notice_rect();
        theme::rounded_box(p, rect, 6, theme::RAISED, theme::BORDER);
        let icon = notice.icon.clone().unwrap_or_else(|| icons::builtin(Builtin::Program));
        icons::draw(p, &icon, rect.left + 14, rect.top + 14, 24, false);
        let left = rect.left + 50;
        let width = rect.right - 12 - left;
        let (title, text) = if notice.title.is_empty() { (&notice.text, "") } else { (&notice.title, notice.text.as_str()) };
        p.text(left, rect.top + 14, &fit(title, width), theme::TEXT, true);
        for (i, line) in wrap(text, width).iter().take(2).enumerate() {
            p.text(left, rect.top + 34 + i as i32 * 16, &bytes(line), theme::TEXT_DIM, false);
        }
    }
}
