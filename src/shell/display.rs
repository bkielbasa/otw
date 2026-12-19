//! The Display page of the Settings window: the screen resolution. The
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

use super::{fit, with_clip, Key, Mods};
use crate::win32::adapter::{Mode, Takes};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

/// How long the question waits before the old mode comes back.
pub const CONFIRM_SECONDS: u64 = 15;
const ROW: i32 = 22;
const BUTTON_H: i32 = 23;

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
}

/// What is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Row(usize),
    Apply,
    Keep,
    Revert,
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
}

impl Page {
    pub fn new(rect: Rect, adapter: String, modes: Vec<Mode>, current: Mode, saved: Option<Mode>, takes: Takes) -> Self {
        let mut page = Self { rect, adapter, modes: Vec::new(), current, saved, takes, selected: 0, scroll: 0, message: None, confirm: None };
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

    pub fn list_rect(&self) -> Rect {
        let top = self.top() + 96;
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
        None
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
        p.utext(left, top + 70, "Screen resolution", theme::text(), true);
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
}
