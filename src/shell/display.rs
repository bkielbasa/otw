//! The Display page of the Settings window: the screen resolution, and
//! night light (#551: on or off, its strength, its schedule). The
//! display adapter's modes (`win32::adapter`) in a list, the one on the
//! screen marked; Apply shows the one chosen. Where the adapter changes
//! the mode at once, a "Keep these display settings?" question follows and
//! the old mode comes back after [`CONFIRM_SECONDS`] without an answer;
//! elsewhere the choice is kept for the next start.
//!
//! The page changes nothing itself: it gives [`Outcome`]s for the shell to
//! act on. Layout and behaviour are plain functions of its state; drawing
//! is the thin last part.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use std::time::{Duration, Instant};

use super::night::{self, Schedule};
use super::{fit, with_clip, Key, Mods};
use crate::win32::adapter::{Mode, Takes};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

/// How long the question waits before the old mode comes back.
pub const CONFIRM_SECONDS: u64 = 15;
const ROW: i32 = 22;
const BUTTON_H: i32 = 23;
/// The scale's buttons in a row (the five scales).
const SCALE_BUTTONS: i32 = 5;

/// The question after a mode was shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirm {
    /// The mode to go back to.
    pub previous: Mode,
    pub started: Instant,
    /// Seconds left, as last shown.
    pub left: u64,
    /// Keep changes (true) or Revert (false) has the keyboard.
    pub keep_focused: bool,
}

/// What a click, key or tick asks the shell to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    /// Show this mode.
    Apply(Mode),
    /// Keep the mode shown (and for the next start).
    Keep,
    /// Go back to the mode before.
    Revert(Mode),
    /// Night light's new settings.
    Night(night::Settings),
    /// The scale chosen, in per cent (#23).
    Scale(u32),
}

/// What is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Row(usize),
    Apply,
    Keep,
    Revert,
    /// Night light's switch, strength buttons (-1, +1), schedule choices
    /// (0 none, 1 sunset to sunrise, 2 set hours) and the set hours'
    /// buttons (0 on, 1 off; -1 earlier, +1 later).
    NightSwitch,
    Strength(i8),
    Schedule(u8),
    Hour(u8, i8),
    /// A scale's button (per cent).
    Scale(u32),
}

pub struct Page {
    pub rect: Rect,
    /// The adapter's name.
    pub adapter: String,
    pub modes: Vec<Mode>,
    /// The mode on the screen.
    pub current: Mode,
    /// The mode kept for the next start, if any.
    pub saved: Option<Mode>,
    pub takes: Takes,
    pub selected: usize,
    pub scroll: usize,
    /// What the last change did (or why it did not).
    pub message: Option<String>,
    pub confirm: Option<Confirm>,
    /// Night light as set (the shell's).
    pub night: night::Settings,
    /// Today's sunset and sunrise where the time zone is, in words (or
    /// why there are none), for the schedule.
    pub sun: String,
    /// The scales the screen offers (per cent), the one chosen and the one
    /// it recommends (#23).
    pub scales: Vec<u32>,
    pub scale: u32,
    pub recommended: u32,
}

impl Page {
    pub fn new(rect: Rect, adapter: String, modes: Vec<Mode>, current: Mode, saved: Option<Mode>, takes: Takes) -> Self {
        let mut page = Self { rect, adapter, modes: Vec::new(), current, saved, takes, selected: 0, scroll: 0, message: None, confirm: None, night: night::Settings::default(), sun: String::new(), scales: vec![100], scale: 100, recommended: 100 };
        page.replace(modes, current, saved);
        page
    }

    /// The adapter's state again (after a change); the selection goes to
    /// the mode on the screen (or the one kept for the next start).
    pub fn replace(&mut self, mut modes: Vec<Mode>, current: Mode, saved: Option<Mode>) {
        // The largest first, as Windows lists them.
        modes.sort_by(|a, b| (b.width, b.height).cmp(&(a.width, a.height)));
        self.modes = modes;
        self.current = current;
        self.saved = saved;
        let shown = if self.takes == Takes::NextStart { saved.unwrap_or(current) } else { current };
        self.selected = self.modes.iter().position(|&m| m == shown).unwrap_or(0);
        self.ensure_visible();
    }

    pub fn selected_mode(&self) -> Option<Mode> {
        self.modes.get(self.selected).copied()
    }

    // ── Layout ───────────────────────────────────────────────────────────

    fn left(&self) -> i32 {
        self.rect.left + 18
    }

    fn top(&self) -> i32 {
        self.rect.top + 14
    }

    /// A scale's button, in a row under the "Scale" heading, as wide as
    /// the list.
    pub fn scale_rect(&self, index: usize) -> Rect {
        let w = 260 / SCALE_BUTTONS;
        Rect::sized(self.left() + index as i32 * w, self.top() + 92, w - 4, BUTTON_H)
    }

    pub fn list_rect(&self) -> Rect {
        let top = self.top() + 172;
        let bottom = (self.rect.bottom - 80).min(top + 12 * ROW).max(top + ROW);
        Rect::new(self.left(), top, self.left() + 260, bottom)
    }

    pub fn visible_rows(&self) -> usize {
        (self.list_rect().height() / ROW).max(1) as usize
    }

    pub fn row_rect(&self, index: usize) -> Option<Rect> {
        let row = index.checked_sub(self.scroll)?;
        if row >= self.visible_rows() || index >= self.modes.len() {
            return None;
        }
        let list = self.list_rect();
        Some(Rect::sized(list.left, list.top + row as i32 * ROW, list.width(), ROW))
    }

    pub fn apply_rect(&self) -> Rect {
        let list = self.list_rect();
        Rect::sized(list.left, list.bottom + 12, 90, BUTTON_H)
    }

    /// The question, over the middle of the page.
    pub fn confirm_rect(&self) -> Rect {
        let (w, h) = (380.min(self.rect.width() - 20), 120);
        Rect::sized(self.rect.left + (self.rect.width() - w) / 2, self.rect.top + (self.rect.height() - h) / 2, w, h)
    }

    pub fn keep_rect(&self) -> Rect {
        let r = self.confirm_rect();
        Rect::sized(r.right - 16 - 2 * 110 - 8, r.bottom - 14 - BUTTON_H, 110, BUTTON_H)
    }

    pub fn revert_rect(&self) -> Rect {
        let r = self.confirm_rect();
        Rect::sized(r.right - 16 - 110, r.bottom - 14 - BUTTON_H, 110, BUTTON_H)
    }

    // Night light, right of the list.

    fn night_left(&self) -> i32 {
        self.list_rect().right + 40
    }

    pub fn night_switch_rect(&self) -> Rect {
        Rect::sized(self.night_left(), self.top() + 92, 40, 20)
    }

    /// The strength's buttons: -1 (weaker) or +1 (stronger).
    pub fn strength_rect(&self, step: i8) -> Rect {
        let x = self.night_left() + if step < 0 { 0 } else { 96 };
        Rect::sized(x, self.top() + 144, 28, BUTTON_H)
    }

    /// The schedule's choices, one under another: 0 none, 1 sunset to
    /// sunrise, 2 set hours.
    pub fn schedule_rect(&self, kind: u8) -> Rect {
        Rect::sized(self.night_left(), self.top() + 196 + i32::from(kind) * (BUTTON_H + 4), 150, BUTTON_H)
    }

    /// The set hours' buttons: `which` 0 (turns on) or 1 (turns off),
    /// `step` -1 (half an hour earlier) or +1 (later).
    pub fn hour_rect(&self, which: u8, step: i8) -> Rect {
        let x = self.night_left() + 64 + if step < 0 { 0 } else { 86 };
        Rect::sized(x, self.top() + 290 + i32::from(which) * (BUTTON_H + 6), 28, BUTTON_H)
    }

    fn night_hit(&self, x: i32, y: i32) -> Option<Hit> {
        if self.night_switch_rect().inflate(4, 4).contains(x, y) {
            return Some(Hit::NightSwitch);
        }
        for step in [-1, 1] {
            if self.strength_rect(step).contains(x, y) {
                return Some(Hit::Strength(step));
            }
        }
        for kind in 0..3 {
            if self.schedule_rect(kind).contains(x, y) {
                return Some(Hit::Schedule(kind));
            }
        }
        if matches!(self.night.schedule, Schedule::Hours { .. }) {
            for which in 0..2 {
                for step in [-1, 1] {
                    if self.hour_rect(which, step).contains(x, y) {
                        return Some(Hit::Hour(which, step));
                    }
                }
            }
        }
        None
    }

    /// Night light changed by `hit`.
    fn night_click(&self, hit: Hit) -> Outcome {
        let mut settings = self.night;
        match hit {
            Hit::NightSwitch => settings.on = !settings.on,
            Hit::Strength(step) => settings.strength = (i32::from(settings.strength) + i32::from(step) * 10).clamp(0, 100) as u8,
            Hit::Schedule(kind) => {
                settings.schedule = match kind {
                    0 => Schedule::Off,
                    1 => Schedule::Sun,
                    _ => match settings.schedule {
                        hours @ Schedule::Hours { .. } => hours,
                        _ => Schedule::Hours { on: night::DEFAULT_HOURS.0, off: night::DEFAULT_HOURS.1 },
                    },
                }
            }
            Hit::Hour(which, step) => {
                if let Schedule::Hours { on, off } = &mut settings.schedule {
                    let hour = if which == 0 { on } else { off };
                    *hour = ((i32::from(*hour) + i32::from(step) * 30).rem_euclid(1440)) as u16;
                }
            }
            _ => {}
        }
        if settings == self.night {
            Outcome::Nothing
        } else {
            Outcome::Night(settings)
        }
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        if self.confirm.is_some() {
            if self.keep_rect().contains(x, y) {
                return Some(Hit::Keep);
            }
            if self.revert_rect().contains(x, y) {
                return Some(Hit::Revert);
            }
            return None;
        }
        if let Some(index) = (self.scroll..self.modes.len()).find(|&i| self.row_rect(i).is_some_and(|r| r.contains(x, y))) {
            return Some(Hit::Row(index));
        }
        if self.apply_rect().contains(x, y) {
            return Some(Hit::Apply);
        }
        if let Some(index) = (0..self.scales.len()).find(|&i| self.scale_rect(i).contains(x, y)) {
            return Some(Hit::Scale(self.scales[index]));
        }
        self.night_hit(x, y)
    }

    // ── Behaviour ────────────────────────────────────────────────────────

    fn ensure_visible(&mut self) {
        let visible = self.visible_rows();
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + visible {
            self.scroll = self.selected + 1 - visible;
        }
    }

    pub fn wheel(&mut self, lines: i32) {
        let max = self.modes.len().saturating_sub(self.visible_rows()) as i32;
        self.scroll = (self.scroll as i32 - lines * 3).clamp(0, max.max(0)) as usize;
    }

    /// Apply: show the mode chosen (nothing when it is on the screen
    /// already and not changed for the next start either).
    pub fn apply(&mut self) -> Outcome {
        let Some(mode) = self.selected_mode() else {
            return Outcome::Nothing;
        };
        let kept = if self.takes == Takes::NextStart { self.saved.unwrap_or(self.current) } else { self.current };
        if mode == kept {
            self.message = Some(format!("{} is the resolution already.", mode.label()));
            return Outcome::Redraw;
        }
        Outcome::Apply(mode)
    }

    /// The mode was shown at once: ask whether to keep it.
    pub fn shown(&mut self, previous: Mode, now: Instant) {
        self.confirm = Some(Confirm { previous, started: now, left: CONFIRM_SECONDS, keep_focused: false });
        self.message = None;
    }

    /// Time passed: the countdown goes on; at its end the old mode comes
    /// back.
    pub fn tick(&mut self, now: Instant) -> Outcome {
        let Some(confirm) = &mut self.confirm else {
            return Outcome::Nothing;
        };
        let gone = now.saturating_duration_since(confirm.started);
        if gone >= Duration::from_secs(CONFIRM_SECONDS) {
            let previous = confirm.previous;
            self.confirm = None;
            return Outcome::Revert(previous);
        }
        let left = CONFIRM_SECONDS - gone.as_secs();
        if left != confirm.left {
            confirm.left = left;
            return Outcome::Redraw;
        }
        Outcome::Nothing
    }

    fn answer(&mut self, keep: bool) -> Outcome {
        let Some(confirm) = self.confirm.take() else {
            return Outcome::Nothing;
        };
        if keep {
            Outcome::Keep
        } else {
            Outcome::Revert(confirm.previous)
        }
    }

    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        match self.hit(x, y) {
            None => Outcome::Nothing,
            Some(Hit::Row(index)) => {
                self.selected = index;
                Outcome::Redraw
            }
            Some(Hit::Apply) => self.apply(),
            Some(Hit::Keep) => self.answer(true),
            Some(Hit::Revert) => self.answer(false),
            Some(Hit::Scale(percent)) if percent != self.scale => Outcome::Scale(percent),
            Some(Hit::Scale(_)) => Outcome::Nothing,
            Some(hit) => self.night_click(hit),
        }
    }

    pub fn key(&mut self, key: Key, _mods: Mods) -> Outcome {
        if let Some(confirm) = &mut self.confirm {
            return match key {
                Key::Tab | Key::Left | Key::Right => {
                    confirm.keep_focused = !confirm.keep_focused;
                    Outcome::Redraw
                }
                Key::Enter => {
                    let keep = confirm.keep_focused;
                    self.answer(keep)
                }
                Key::Escape => self.answer(false),
                _ => Outcome::Nothing,
            };
        }
        let count = self.modes.len();
        match key {
            Key::Up if count > 0 => {
                self.selected = self.selected.saturating_sub(1);
                self.ensure_visible();
                Outcome::Redraw
            }
            Key::Down if count > 0 => {
                self.selected = (self.selected + 1).min(count - 1);
                self.ensure_visible();
                Outcome::Redraw
            }
            Key::Home if count > 0 => {
                self.selected = 0;
                self.ensure_visible();
                Outcome::Redraw
            }
            Key::End if count > 0 => {
                self.selected = count - 1;
                self.ensure_visible();
                Outcome::Redraw
            }
            Key::Enter => self.apply(),
            // Night light by the keyboard: N turns it on and off, + and -
            // change its strength.
            Key::Char('n' | 'N') => self.night_click(Hit::NightSwitch),
            Key::Char('+' | '=') => self.night_click(Hit::Strength(1)),
            Key::Char('-') => self.night_click(Hit::Strength(-1)),
            _ => Outcome::Nothing,
        }
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub fn paint(&self, p: &mut Painter<'_>) {
        let r = self.rect;
        p.fill(r, theme::surface());
        let (left, top) = (self.left(), self.top());
        let width = r.right - 18 - left;
        p.utext(left, top, "Display", theme::text(), true);
        p.utext(left, top + 18, &fit(&format!("Adapter: {}", self.adapter), width), theme::text_dim(), false);
        let how = match self.takes {
            Takes::Now => "A new resolution shows at once; you are asked whether to keep it.",
            Takes::NextStart => "This display changes resolution when OTW next starts.",
        };
        p.utext(left, top + 36, &fit(how, width), theme::text_dim(), false);
        self.paint_scale(p, width);
        p.utext(left, top + 146, "Screen resolution", theme::text(), true);
        let list = self.list_rect();
        theme::rounded_box(p, list.inflate(1, 1), 3, theme::well(), theme::border());
        with_clip(p, list, |p| {
            for index in self.scroll..self.modes.len() {
                let Some(row) = self.row_rect(index) else {
                    break;
                };
                let mode = self.modes[index];
                if index == self.selected {
                    p.fill(row, theme::selection());
                }
                p.utext(row.left + 8, row.top + (ROW - 13) / 2, &mode.label(), theme::text(), false);
                let note = if mode == self.current {
                    "current"
                } else if self.saved == Some(mode) {
                    "next start"
                } else {
                    ""
                };
                if !note.is_empty() {
                    let note = String::from(note);
                    p.utext(row.right - 8 - glyphs::width(&note), row.top + (ROW - 13) / 2, &note, theme::text_dim(), false);
                }
            }
        });
        paint_button(p, self.apply_rect(), "Apply", true, false);
        if let Some(message) = &self.message {
            p.utext(left, self.apply_rect().bottom + 12, &fit(message, width), theme::text_dim(), false);
        }
        self.paint_night(p);
        if let Some(confirm) = &self.confirm {
            let c = self.confirm_rect();
            theme::rounded_box(p, c, 6, theme::raised(), theme::accent());
            p.utext(c.left + 16, c.top + 14, "Keep these display settings?", theme::text(), true);
            let text = format!("Going back to {} in {} seconds.", confirm.previous.label(), confirm.left);
            p.utext(c.left + 16, c.top + 36, &fit(&text, c.width() - 32), theme::text_dim(), false);
            paint_button(p, self.keep_rect(), "Keep changes", false, confirm.keep_focused);
            paint_button(p, self.revert_rect(), "Revert", true, !confirm.keep_focused);
        }
    }
}

impl Page {
    /// The scale's buttons, the one chosen marked, and what it does.
    fn paint_scale(&self, p: &mut Painter<'_>, width: i32) {
        let (left, top) = (self.left(), self.top());
        p.utext(left, top + 70, "Scale", theme::text(), true);
        for (index, &percent) in self.scales.iter().enumerate() {
            let r = self.scale_rect(index);
            if percent == self.scale {
                theme::rounded(p, r, 4, theme::selection());
            } else {
                theme::rounded_box(p, r, 4, theme::raised(), theme::border());
            }
            let label = format!("{percent}%");
            p.utext(r.left + (r.width() - glyphs::width(&label)) / 2, r.top + (BUTTON_H - 13) / 2, &label, theme::text(), percent == self.scale);
        }
        let note = format!("Recommended: {} %. Programs take a new scale when you next sign in.", self.recommended);
        p.utext(left, top + 120, &fit(&note, width.min(self.night_left() - left - 8)), theme::text_dim(), false);
    }

    fn paint_night(&self, p: &mut Painter<'_>) {
        let left = self.night_left();
        let top = self.top();
        let width = (self.rect.right - 18 - left).max(0);
        p.utext(left, top + 70, "Night light", theme::text(), true);
        let night = &self.night;
        super::form::switch(p, self.night_switch_rect(), night.on, true, if night.on { "On (N)" } else { "Off (N)" });
        p.utext(left, top + 126, &fit("Strength (+ and - keys)", width), theme::text(), false);
        paint_button(p, self.strength_rect(-1), "-", false, false);
        paint_button(p, self.strength_rect(1), "+", false, false);
        let strength = format!("{} %", night.strength);
        let minus = self.strength_rect(-1);
        let room = self.strength_rect(1).left - minus.right;
        p.utext(minus.right + (room - glyphs::width(&strength)) / 2, minus.top + (BUTTON_H - 13) / 2, &strength, theme::text(), false);
        p.utext(left, top + 178, "Schedule", theme::text(), false);
        let kind = match night.schedule {
            Schedule::Off => 0,
            Schedule::Sun => 1,
            Schedule::Hours { .. } => 2,
        };
        for (index, label) in ["Not scheduled", "Sunset to sunrise", "Set hours"].into_iter().enumerate() {
            let r = self.schedule_rect(index as u8);
            if index == kind {
                theme::rounded(p, r, 4, theme::selection());
            } else {
                theme::rounded_box(p, r, 4, theme::raised(), theme::border());
            }
            p.utext(r.left + 10, r.top + (BUTTON_H - 13) / 2, label, theme::text(), index == kind);
        }
        match night.schedule {
            Schedule::Hours { on, off } => {
                for (which, (label, minute)) in [("Turn on", on), ("Turn off", off)].into_iter().enumerate() {
                    let minus = self.hour_rect(which as u8, -1);
                    p.utext(left, minus.top + (BUTTON_H - 13) / 2, label, theme::text(), false);
                    paint_button(p, minus, "-", false, false);
                    paint_button(p, self.hour_rect(which as u8, 1), "+", false, false);
                    let time = format!("{:02}:{:02}", minute / 60, minute % 60);
                    let room = self.hour_rect(which as u8, 1).left - minus.right;
                    p.utext(minus.right + (room - glyphs::width(&time)) / 2, minus.top + (BUTTON_H - 13) / 2, &time, theme::text(), false);
                }
            }
            Schedule::Sun => {
                p.utext(left, top + 292, &fit(&self.sun, width), theme::text_dim(), false);
            }
            Schedule::Off => {}
        }
    }
}

fn paint_button(p: &mut Painter<'_>, rect: Rect, label: &str, default: bool, focused: bool) {
    if default {
        theme::rounded(p, rect, 4, theme::accent_strong());
    } else {
        theme::rounded_box(p, rect, 4, theme::raised(), theme::border());
    }
    if focused {
        theme::outline(p, rect.inflate(2, 2), theme::accent());
    }
    let text = String::from(label);
    p.utext(rect.left + (rect.width() - glyphs::width(&text)) / 2, rect.top + (rect.height() - 13) / 2, &text, if default { 0xFFFFFF } else { theme::text() }, false);
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn modes() -> Vec<Mode> {
        vec![Mode::new(800, 600), Mode::new(1024, 768), Mode::new(1280, 1024)]
    }

    fn page(takes: Takes) -> Page {
        Page::new(Rect::new(200, 50, 830, 580), "Test".into(), modes(), Mode::new(1024, 768), None, takes)
    }

    fn center(rect: Rect) -> (i32, i32) {
        (rect.left + rect.width() / 2, rect.top + rect.height() / 2)
    }

    /// #551: night light's parts on the page.
    #[test]
    fn night_light_is_switched_and_set_on_the_page() {
        use night::Settings;
        let mut page = page(Takes::Now);
        let switch = center(page.night_switch_rect());
        assert_eq!(page.click(switch.0, switch.1), Outcome::Night(Settings { on: true, ..Settings::default() }));
        assert_eq!(page.key(Key::Char('N'), Mods::default()), Outcome::Night(Settings { on: true, ..Settings::default() }));
        let (x, y) = center(page.strength_rect(-1));
        assert_eq!(page.click(x, y), Outcome::Night(Settings { strength: 40, ..Settings::default() }));
        assert_eq!(page.key(Key::Char('+'), Mods::default()), Outcome::Night(Settings { strength: 60, ..Settings::default() }));
        page.night.strength = 100;
        assert_eq!(page.key(Key::Char('+'), Mods::default()), Outcome::Nothing, "at most 100 %");
        page.night.strength = 50;
        let (x, y) = center(page.schedule_rect(1));
        assert_eq!(page.click(x, y), Outcome::Night(Settings { schedule: Schedule::Sun, ..Settings::default() }));
        // The hours' buttons only with set hours, half an hour a click,
        // round midnight.
        assert_eq!(page.hit(center(page.hour_rect(0, 1)).0, center(page.hour_rect(0, 1)).1), None);
        page.night.schedule = Schedule::Hours { on: 23 * 60 + 30, off: 7 * 60 };
        let (x, y) = center(page.hour_rect(0, 1));
        assert_eq!(page.click(x, y), Outcome::Night(Settings { schedule: Schedule::Hours { on: 0, off: 7 * 60 }, ..Settings::default() }));
        let (x, y) = center(page.hour_rect(1, -1));
        assert_eq!(page.click(x, y), Outcome::Night(Settings { schedule: Schedule::Hours { on: 23 * 60 + 30, off: 6 * 60 + 30 }, ..Settings::default() }));
        // Set hours chosen again keeps the hours.
        let (x, y) = center(page.schedule_rect(2));
        assert_eq!(page.click(x, y), Outcome::Nothing);
        // Its parts are inside the page.
        for r in [page.night_switch_rect(), page.strength_rect(1), page.schedule_rect(2), page.hour_rect(1, 1)] {
            assert!(r.right <= page.rect.right && r.bottom <= page.rect.bottom, "{r:?} in {:?}", page.rect);
        }
    }

    #[test]
    fn the_list_starts_on_the_mode_on_the_screen() {
        let page = page(Takes::Now);
        assert_eq!(page.selected_mode(), Some(Mode::new(1024, 768)));
        // A choice kept for the next start is where a firmware's page starts.
        let mut firmware = page;
        firmware.takes = Takes::NextStart;
        firmware.replace(modes(), Mode::new(1024, 768), Some(Mode::new(800, 600)));
        assert_eq!(firmware.selected_mode(), Some(Mode::new(800, 600)));
    }

    #[test]
    fn apply_asks_for_the_mode_chosen_only_when_it_changes_something() {
        let mut page = page(Takes::Now);
        assert_eq!(page.apply(), Outcome::Redraw);
        assert!(page.message.as_deref().unwrap().contains("already"));
        // The largest first.
        assert_eq!(page.modes[0], Mode::new(1280, 1024));
        let row = page.row_rect(0).unwrap();
        let (x, y) = center(row);
        assert_eq!(page.click(x, y), Outcome::Redraw);
        let (x, y) = center(page.apply_rect());
        assert_eq!(page.click(x, y), Outcome::Apply(Mode::new(1280, 1024)));
        // By keyboard: Down twice, then Enter.
        page.key(Key::Down, Mods::default());
        page.key(Key::Down, Mods::default());
        assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::Apply(Mode::new(800, 600)));
    }

    #[test]
    fn the_question_reverts_after_fifteen_seconds_without_an_answer() {
        let mut page = page(Takes::Now);
        let start = crate::shell::now();
        page.shown(Mode::new(1024, 768), start);
        assert_eq!(page.tick(start + Duration::from_millis(500)), Outcome::Nothing);
        assert_eq!(page.tick(start + Duration::from_secs(1)), Outcome::Redraw);
        assert_eq!(page.confirm.as_ref().unwrap().left, 14);
        assert_eq!(page.tick(start + Duration::from_secs(14)), Outcome::Redraw);
        assert_eq!(page.tick(start + Duration::from_secs(15)), Outcome::Revert(Mode::new(1024, 768)));
        assert!(page.confirm.is_none());
        assert_eq!(page.tick(start + Duration::from_secs(16)), Outcome::Nothing);
    }

    #[test]
    fn the_question_is_answered_by_mouse_and_keyboard() {
        let mut page = page(Takes::Now);
        let now = crate::shell::now();
        page.shown(Mode::new(800, 600), now);
        // While it is asked, the list does not take clicks.
        let (x, y) = center(page.apply_rect());
        assert_eq!(page.hit(x, y), None);
        let (x, y) = center(page.keep_rect());
        assert_eq!(page.click(x, y), Outcome::Keep);
        page.shown(Mode::new(800, 600), now);
        let (x, y) = center(page.revert_rect());
        assert_eq!(page.click(x, y), Outcome::Revert(Mode::new(800, 600)));
        // Enter answers Revert unless Keep changes was chosen with Tab.
        page.shown(Mode::new(800, 600), now);
        assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::Revert(Mode::new(800, 600)));
        page.shown(Mode::new(800, 600), now);
        page.key(Key::Tab, Mods::default());
        assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::Keep);
        page.shown(Mode::new(800, 600), now);
        assert_eq!(page.key(Key::Escape, Mods::default()), Outcome::Revert(Mode::new(800, 600)));
        // Everything fits in the page.
        assert!(page.rect.contains(page.keep_rect().left, page.keep_rect().bottom));
        assert!(page.apply_rect().bottom < page.rect.bottom);
    }

    #[test]
    fn long_lists_scroll_to_the_selection() {
        let many: Vec<Mode> = crate::win32::adapter::STANDARD.to_vec();
        let mut page = Page::new(Rect::new(0, 0, 600, 300), "Test".into(), many.clone(), many[0], None, Takes::Now);
        assert!(page.visible_rows() < many.len());
        page.key(Key::End, Mods::default());
        assert_eq!(page.selected, many.len() - 1);
        assert!(page.row_rect(page.selected).is_some());
        page.key(Key::Home, Mods::default());
        assert_eq!(page.scroll, 0);
        page.wheel(-10);
        assert_eq!(page.scroll, many.len() - page.visible_rows());
    }

    /// #23: the scale's buttons, in a row over the resolutions.
    #[test]
    fn a_scale_is_chosen_by_its_button() {
        let mut page = page(Takes::Now);
        (page.scales, page.scale, page.recommended) = (vec![100, 125, 150, 175], 125, 125);
        let first = page.scale_rect(0);
        assert!(first.bottom < page.list_rect().top, "over the list");
        assert!(page.scale_rect(3).right <= page.list_rect().right, "as wide as the list");
        let (x, y) = center(page.scale_rect(2));
        assert_eq!(page.click(x, y), Outcome::Scale(150));
        let (x, y) = center(page.scale_rect(1));
        assert_eq!(page.click(x, y), Outcome::Nothing, "the one chosen already");
        let (x, y) = center(page.scale_rect(4));
        assert_eq!(page.click(x, y), Outcome::Nothing, "a scale not offered");
    }
}
