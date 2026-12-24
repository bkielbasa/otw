//! The launcher's window: a search box in the upper middle of the screen,
//! the results under it in sections, the action panel (Ctrl+K) over them,
//! a question before what cannot be undone, and a legend of the keys at
//! the bottom. Keyboard first; the mouse works too.
//!
//! Keys:
//!
//! - typing edits the search (Home, End, the arrows left and right,
//!   Ctrl+A, Ctrl+Backspace for a word); every change lists again;
//! - Up and Down (and Page Up and Page Down) move through the results;
//! - Enter does the result's first action, Ctrl+Enter its second,
//!   Ctrl+Shift+Enter opens a program as administrator, Ctrl+Shift+C
//!   copies a path, Ctrl+1 to Ctrl+9 do the first action of the nth
//!   result;
//! - Tab, Ctrl+K, or Right at the end of the text opens the action panel
//!   (Up, Down, Enter; Left, Tab or Esc close it);
//! - Esc closes the panel or the question, else the launcher.
//!
//! Pure but for drawing: keys and clicks become an [`Outcome`] for the
//! shell.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::icons::{self, Bitmap};
use super::super::panel::{self, Scale};
use super::super::{Edit, Key, Look, Mods};
use super::model::{Action, Do, Entry, Icon, Kind};
use super::rank::{Listing, Row};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

// Sizes at 100 %.
const WIDTH: i32 = 720;
const SEARCH_H: i32 = 54;
const ROW_H: i32 = 44;
const HEADER_H: i32 = 26;
const FOOTER_H: i32 = 30;
const PAD: i32 = 10;
const ICON: i32 = 32;
const PANEL_W: i32 = 320;
const PANEL_ROW: i32 = 30;
/// The most rows' height of results shown at once (then it scrolls).
const LIST_MAX: i32 = 9 * ROW_H + 2 * HEADER_H;
const SEARCH_TEXT: i32 = 18;

pub const PLACEHOLDER: &str = "Search programs, files, settings, sums, units...";

/// What the shell should do after a key or a click.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Nothing,
    Redraw,
    Close,
    /// The search changed: list again.
    Query,
    /// Do this action; `id` is the result's (for the history) and `query`
    /// what was typed.
    Run { action: Action, id: String, query: String },
}

/// A question before an action that cannot be undone.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub action: Action,
    pub id: String,
    pub title: String,
}

pub struct Launcher {
    pub edit: Edit,
    pub listing: Listing,
    /// The row selected (always a result's), if there are any.
    pub selected: Option<usize>,
    /// The first row shown.
    pub scroll: usize,
    /// The action panel, open, with its selected action.
    pub panel: Option<usize>,
    pub question: Option<Question>,
    pub screen: (i32, i32),
    pub scale: Scale,
    /// The row under the pointer.
    pub hover: Option<usize>,
    /// The shortcut, for the legend.
    pub hotkey: String,
    /// What the last action did ("Restored ..."), at the bottom in place
    /// of the legend until something is typed (red when it failed).
    pub note: Option<(String, bool)>,
    /// The answer to what was typed took this long (shown nowhere; for
    /// the tests and the trace).
    pub took_us: u64,
}

impl Launcher {
    pub fn new(screen: (i32, i32), scale: Scale, hotkey: &str) -> Self {
        Self { edit: Edit::new("", false), listing: Listing::default(), selected: None, scroll: 0, panel: None, question: None, screen, scale, hover: None, hotkey: hotkey.to_string(), note: None, took_us: 0 }
    }

    pub fn query(&self) -> &str {
        &self.edit.text
    }

    /// Type `text` in place of the search (a quicklink's name).
    pub fn set_query(&mut self, text: &str) {
        self.edit = Edit::new(text, false);
    }

    /// Show a new listing for the search: the first result selected.
    pub fn show(&mut self, listing: Listing) {
        self.listing = listing;
        self.selected = self.listing.items().first().copied();
        self.scroll = 0;
        self.panel = None;
        self.hover = None;
    }

    pub fn selected_entry(&self) -> Option<&Entry> {
        self.listing.at(self.selected?).map(|s| &s.entry)
    }

    // ── Layout ───────────────────────────────────────────────────────────

    fn px(&self, n: i32) -> i32 {
        self.scale.px(n)
    }

    fn row_h(&self, row: &Row) -> i32 {
        match row {
            Row::Header(_) => self.px(HEADER_H),
            Row::Item(_) => self.px(ROW_H),
        }
    }

    /// The height of the list shown (all rows, up to the most).
    fn list_h(&self) -> i32 {
        if self.question.is_some() {
            return self.px(ROW_H * 3);
        }
        let all: i32 = self.listing.rows.iter().map(|r| self.row_h(r)).sum();
        let max = self.px(LIST_MAX).min(self.screen.1 - self.top() - self.px(SEARCH_H + FOOTER_H + 40)).max(self.px(ROW_H));
        if self.listing.rows.is_empty() {
            return if self.query().trim().is_empty() { self.px(ROW_H) } else { 0 };
        }
        all.min(max)
    }

    fn top(&self) -> i32 {
        (self.screen.1 * 18 / 100).max(self.px(20))
    }

    /// The window.
    pub fn rect(&self) -> Rect {
        let w = self.px(WIDTH).min(self.screen.0 - self.px(40)).max(self.px(200));
        let h = self.px(SEARCH_H) + self.list_h() + self.px(FOOTER_H);
        let left = (self.screen.0 - w) / 2;
        Rect::sized(left, self.top(), w, h)
    }

    pub fn search_rect(&self) -> Rect {
        let r = self.rect();
        Rect::new(r.left, r.top, r.right, r.top + self.px(SEARCH_H))
    }

    fn list_rect(&self) -> Rect {
        let r = self.rect();
        let top = r.top + self.px(SEARCH_H);
        Rect::new(r.left, top, r.right, top + self.list_h())
    }

    fn footer_rect(&self) -> Rect {
        let r = self.rect();
        Rect::new(r.left, r.bottom - self.px(FOOTER_H), r.right, r.bottom)
    }

    /// Where each row shown is: (row, its rectangle).
    pub fn row_rects(&self) -> Vec<(usize, Rect)> {
        let list = self.list_rect();
        let mut y = list.top;
        let mut out = Vec::new();
        for (index, row) in self.listing.rows.iter().enumerate().skip(self.scroll) {
            let h = self.row_h(row);
            if y + h > list.bottom {
                break;
            }
            out.push((index, Rect::new(list.left + self.px(6), y, list.right - self.px(6), y + h)));
            y += h;
        }
        out
    }

    /// The action panel's rectangle and its rows.
    pub fn panel_rects(&self) -> Option<(Rect, Vec<Rect>)> {
        self.panel?;
        let actions = &self.selected_entry()?.actions;
        let r = self.rect();
        let w = self.px(PANEL_W).min(r.width() - self.px(20));
        let h = self.px(PANEL_ROW) * (actions.len() as i32 + 1) + self.px(12);
        let rect = Rect::new(r.right - w - self.px(8), r.bottom - self.px(FOOTER_H) - h - self.px(4), r.right - self.px(8), r.bottom - self.px(FOOTER_H) - self.px(4));
        let rows = (0..actions.len() as i32).map(|i| {
            let top = rect.top + self.px(6) + self.px(PANEL_ROW) * (i + 1);
            Rect::new(rect.left + self.px(6), top, rect.right - self.px(6), top + self.px(PANEL_ROW))
        });
        Some((rect, rows.collect()))
    }

    /// Keep the selected row in view.
    fn reveal(&mut self) {
        let Some(selected) = self.selected else { return };
        // The section's heading too, when the first of a section.
        let first = if selected > 0 && matches!(self.listing.rows.get(selected - 1), Some(Row::Header(_))) { selected - 1 } else { selected };
        if first < self.scroll {
            self.scroll = first;
            return;
        }
        while self.scroll < selected && !self.row_rects().iter().any(|(i, _)| *i == selected) {
            self.scroll += 1;
        }
    }

    // ── Keys ─────────────────────────────────────────────────────────────

    fn run(&self, action: &Action) -> Outcome {
        let id = self.selected_entry().map(|e| e.id.clone()).unwrap_or_default();
        Outcome::Run { action: action.clone(), id, query: self.query().to_string() }
    }

    /// An action chosen: asked about first when it says so.
    fn choose(&mut self, action: Action) -> Outcome {
        if action.confirm.is_some() {
            let id = self.selected_entry().map(|e| e.id.clone()).unwrap_or_default();
            let title = self.selected_entry().map(|e| e.title.clone()).unwrap_or_default();
            self.question = Some(Question { action, id, title });
            self.panel = None;
            return Outcome::Redraw;
        }
        self.run(&action)
    }

    fn action_where(&self, test: impl Fn(&Action) -> bool) -> Option<Action> {
        self.selected_entry()?.actions.iter().find(|a| test(a)).cloned()
    }

    fn step(&mut self, by: i32) {
        let items = self.listing.items();
        if items.is_empty() {
            return;
        }
        let at = self.selected.and_then(|s| items.iter().position(|&i| i == s)).unwrap_or(0) as i32;
        let next = (at + by).clamp(0, items.len() as i32 - 1) as usize;
        self.selected = Some(items[next]);
        self.reveal();
    }

    /// A key, with the launcher open.
    pub fn key(&mut self, key: Key, mods: Mods) -> Outcome {
        if let Some(question) = &self.question {
            return match key {
                Key::Enter | Key::Char('y' | 'Y') => {
                    let Question { action, id, .. } = question.clone();
                    self.question = None;
                    Outcome::Run { action, id, query: self.query().to_string() }
                }
                Key::Escape | Key::Char('n' | 'N') | Key::Backspace => {
                    self.question = None;
                    Outcome::Redraw
                }
                _ => Outcome::Nothing,
            };
        }
        if let Some(at) = self.panel {
            let count = self.selected_entry().map_or(0, |e| e.actions.len());
            match key {
                Key::Escape | Key::Left | Key::Tab => self.panel = None,
                Key::Char('k' | 'K') if mods.ctrl => self.panel = None,
                Key::Up => self.panel = Some(at.saturating_sub(1)),
                Key::Down => self.panel = Some((at + 1).min(count.saturating_sub(1))),
                Key::Home => self.panel = Some(0),
                Key::End => self.panel = Some(count.saturating_sub(1)),
                Key::Enter => {
                    let action = self.selected_entry().and_then(|e| e.actions.get(at)).cloned();
                    self.panel = None;
                    return match action {
                        Some(action) => self.choose(action),
                        None => Outcome::Redraw,
                    };
                }
                _ => return Outcome::Nothing,
            }
            return Outcome::Redraw;
        }
        match key {
            Key::Escape => return Outcome::Close,
            Key::Up => self.step(-1),
            Key::Down => self.step(1),
            Key::PageUp => self.step(-5),
            Key::PageDown => self.step(5),
            Key::Enter if mods.ctrl && mods.shift => {
                return match self.action_where(|a| matches!(a.act, Do::OpenAsAdmin(_))) {
                    Some(action) => self.choose(action),
                    None => Outcome::Nothing,
                };
            }
            Key::Enter if mods.ctrl => {
                return match self.selected_entry().and_then(|e| e.actions.get(1)).cloned() {
                    Some(action) => self.choose(action),
                    None => Outcome::Nothing,
                };
            }
            Key::Enter => {
                return match self.selected_entry().and_then(|e| e.actions.first()).cloned() {
                    Some(action) => self.choose(action),
                    None => Outcome::Nothing,
                };
            }
            Key::Char('c' | 'C') if mods.ctrl && mods.shift => {
                return match self.action_where(|a| a.keys == "Ctrl+Shift+C") {
                    Some(action) => self.choose(action),
                    None => Outcome::Nothing,
                };
            }
            Key::Char(d @ '1'..='9') if mods.ctrl => {
                let n = d as usize - '1' as usize;
                let Some(&row) = self.listing.items().get(n) else { return Outcome::Nothing };
                self.selected = Some(row);
                return match self.selected_entry().and_then(|e| e.actions.first()).cloned() {
                    Some(action) => self.choose(action),
                    None => Outcome::Redraw,
                };
            }
            Key::Tab => return self.open_panel(),
            Key::Char('k' | 'K') if mods.ctrl => return self.open_panel(),
            Key::Right if !mods.shift && !mods.ctrl && self.edit.caret() == self.edit.text.len() && !self.edit.has_selection() => return self.open_panel(),
            key => {
                let before = self.edit.text.clone();
                if !self.edit.key(key, mods) {
                    return Outcome::Nothing;
                }
                if self.edit.text != before {
                    self.note = None;
                    return Outcome::Query;
                }
                return Outcome::Redraw;
            }
        }
        Outcome::Redraw
    }

    fn open_panel(&mut self) -> Outcome {
        if self.selected_entry().is_some_and(|e| !e.actions.is_empty()) {
            self.panel = Some(0);
            Outcome::Redraw
        } else {
            Outcome::Nothing
        }
    }

    // ── The mouse ────────────────────────────────────────────────────────

    /// A press: on a result does its first action, on an action does it;
    /// outside the window closes it.
    pub fn press(&mut self, x: i32, y: i32) -> Outcome {
        if let Some((rect, rows)) = self.panel_rects() {
            if let Some(at) = rows.iter().position(|r| r.contains(x, y)) {
                self.panel = Some(at);
                return self.key(Key::Enter, Mods::default());
            }
            if rect.contains(x, y) {
                return Outcome::Nothing;
            }
            self.panel = None;
            return Outcome::Redraw;
        }
        if !self.rect().contains(x, y) {
            return Outcome::Close;
        }
        if self.question.is_some() {
            return Outcome::Nothing;
        }
        if let Some((row, _)) = self.row_rects().into_iter().find(|(i, r)| r.contains(x, y) && matches!(self.listing.rows[*i], Row::Item(_))) {
            self.selected = Some(row);
            return self.key(Key::Enter, Mods::default());
        }
        Outcome::Nothing
    }

    pub fn hover_at(&mut self, x: i32, y: i32) -> bool {
        let hover = self.row_rects().into_iter().find(|(i, r)| r.contains(x, y) && matches!(self.listing.rows[*i], Row::Item(_))).map(|(i, _)| i);
        let changed = hover != self.hover;
        self.hover = hover;
        changed
    }

    pub fn wheel(&mut self, lines: i32) {
        let max = self.listing.rows.len().saturating_sub(1);
        self.scroll = (self.scroll as i32 - lines).clamp(0, max as i32) as usize;
    }

    // ── Speaking ─────────────────────────────────────────────────────────

    /// What a screen reader says: the selected result and its kind, its
    /// place among the results; or the action, or the question.
    pub fn spoken(&self) -> String {
        if let Some(q) = &self.question {
            return format!("{} Enter to go on, Escape to cancel.", q.action.confirm.clone().unwrap_or_default());
        }
        let note = self.note.as_ref().map(|(n, _)| format!("{n} ")).unwrap_or_default();
        let Some(entry) = self.selected_entry() else {
            return if !note.is_empty() {
                note.trim_end().to_string()
            } else if self.query().trim().is_empty() { String::from("Launcher, type to search") } else { format!("No results for {}", self.query()) };
        };
        if let Some(at) = self.panel {
            if let Some(action) = entry.actions.get(at) {
                let keys = if action.keys.is_empty() { String::new() } else { format!(", {}", action.keys) };
                return format!("{}, action {} of {}{keys}", action.label, at + 1, entry.actions.len());
            }
        }
        let items = self.listing.items();
        let n = self.selected.and_then(|s| items.iter().position(|&i| i == s)).unwrap_or(0) + 1;
        let kind = match entry.kind {
            Kind::Fallback => String::new(),
            kind => format!(", {}", kind.word().to_ascii_lowercase()),
        };
        let state = if entry.accessory.is_empty() || entry.kind == Kind::Answer { String::new() } else { format!(", {}", entry.accessory) };
        format!("{note}{}{kind}{state}, {} of {}", entry.title, n, items.len())
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    /// Draw it; `icon` gives a result's icon (and whether it is a
    /// shortcut's, for the arrow).
    pub fn paint(&self, p: &mut Painter<'_>, icon: &dyn Fn(&Icon) -> (Bitmap, bool)) {
        let s = self.scale;
        let r = self.rect();
        // A soft shadow, then the window.
        theme::rounded(p, Rect::new(r.left + s.px(2), r.top + s.px(4), r.right + s.px(2), r.bottom + s.px(6)), s.px(12), 0x050506);
        theme::rounded_box(p, r, s.px(12), theme::surface(), theme::border());
        self.paint_search(p);
        p.hline(r.left + 1, r.right - 1, r.top + s.px(SEARCH_H) - 1, theme::border());
        if let Some(question) = &self.question {
            self.paint_question(p, question);
        } else {
            self.paint_list(p, icon);
        }
        self.paint_footer(p);
        if self.panel.is_some() {
            self.paint_panel(p);
        }
    }

    fn paint_search(&self, p: &mut Painter<'_>) {
        let s = self.scale;
        let r = self.search_rect();
        // A magnifying glass.
        let (cx, cy) = (r.left + s.px(PAD + 14), r.top + r.height() / 2 - s.px(2));
        let lens = s.px(7);
        theme::rounded_box(p, Rect::new(cx - lens, cy - lens, cx + lens, cy + lens), lens, theme::surface(), theme::text_dim());
        theme::rounded(p, Rect::new(cx - lens + 2, cy - lens + 2, cx + lens - 2, cy + lens - 2), lens - 2, theme::surface());
        for i in 0..s.px(6) {
            p.hline(cx + lens - 2 + i, cx + lens + i, cy + lens - 2 + i, theme::text_dim());
        }
        let x = r.left + s.px(PAD + 36);
        let h = crate::win32::user::face_height(s.text(SEARCH_TEXT), false);
        let y = r.top + (r.height() - h) / 2;
        let text = self.query();
        if text.is_empty() {
            panel::text(p, x, y, PLACEHOLDER, theme::text_dim(), false, SEARCH_TEXT, s);
            p.vline(x, y, y + h, theme::text());
            return;
        }
        self.edit.paint(p, &self.search_look(), theme::text(), true);
    }

    /// Where the search box's text is (for drawing it and for presses in
    /// it).
    pub fn search_look(&self) -> Look {
        let s = self.scale;
        let r = self.search_rect();
        let x = r.left + s.px(PAD + 36);
        let size = s.text(SEARCH_TEXT);
        let h = crate::win32::user::face_height(size, false);
        Look { x, y: r.top + (r.height() - h) / 2, width: r.right - s.px(PAD) - x, size }
    }

    fn paint_list(&self, p: &mut Painter<'_>, icon: &dyn Fn(&Icon) -> (Bitmap, bool)) {
        let s = self.scale;
        let list = self.list_rect();
        if self.listing.rows.is_empty() {
            if self.query().trim().is_empty() {
                let hint = "Type to find a program, file, setting or command; a sum or \"5 km in miles\"; > runs a command.";
                let hint = panel::fit(hint, list.width() - s.px(2 * PAD), false, panel::TEXT, s);
                panel::text(p, list.left + s.px(PAD + 6), list.top + s.px(14), &hint, theme::text_dim(), false, panel::TEXT, s);
            }
            return;
        }
        for (index, rect) in self.row_rects() {
            match &self.listing.rows[index] {
                Row::Header(title) => {
                    panel::text(p, rect.left + s.px(8), rect.top + s.px(8), title, theme::text_dim(), true, 12, s);
                }
                Row::Item(i) => {
                    let shown = &self.listing.shown[*i];
                    let selected = self.selected == Some(index);
                    if selected {
                        theme::rounded(p, rect, s.px(6), theme::selection());
                    } else if self.hover == Some(index) {
                        theme::rounded(p, rect, s.px(6), theme::menu_hot());
                    }
                    self.paint_item(p, rect, &shown.entry, &shown.positions, selected, icon);
                }
            }
        }
        // A scroll thumb when not every row fits.
        let shown_rows = self.row_rects().len();
        if shown_rows < self.listing.rows.len() {
            let total = self.listing.rows.len() as i32;
            let h = list.height();
            let thumb = (h * shown_rows as i32 / total).max(s.px(16));
            let top = list.top + (h - thumb) * self.scroll as i32 / (total - shown_rows as i32).max(1);
            theme::rounded(p, Rect::new(list.right - s.px(5), top, list.right - s.px(2), top + thumb), s.px(2), theme::scroll_thumb());
        }
    }

    fn paint_item(&self, p: &mut Painter<'_>, rect: Rect, entry: &Entry, positions: &[usize], selected: bool, icon: &dyn Fn(&Icon) -> (Bitmap, bool)) {
        let s = self.scale;
        let size = s.px(ICON);
        let ix = rect.left + s.px(8);
        let iy = rect.top + (rect.height() - size) / 2;
        let (bitmap, overlay) = icon(&entry.icon);
        icons::draw(p, &bitmap, ix, iy, size, false);
        if overlay {
            icons::draw_shortcut_overlay(p, ix, iy, size);
        }
        let left = ix + size + s.px(12);
        // The kind, or a state, at the right.
        let right_text = entry.right_text();
        let right_w = if right_text.is_empty() { 0 } else { panel::width(right_text, false, 12, s) };
        if !right_text.is_empty() {
            let colour = if selected { theme::text() } else { theme::text_dim() };
            panel::text(p, rect.right - s.px(12) - right_w, rect.top + (rect.height() - s.px(14)) / 2, right_text, colour, false, 12, s);
        }
        let room = rect.right - s.px(24) - right_w - left;
        let answer = entry.kind == Kind::Answer;
        let title_size = if answer { 16 } else { 14 };
        let title_y = rect.top + s.px(if entry.subtitle.is_empty() { 14 } else { 5 });
        let title = panel::fit(&entry.title, room, answer, title_size, s);
        // The letters that matched, in the accent (`positions` are byte
        // offsets of the title; a grapheme is drawn whole).
        let mut x = left;
        let mut at = 0;
        for piece in crate::shell::glyphs::graphemes(&title) {
            let range = at..at + piece.len();
            at = range.end;
            let hit = title.len() == entry.title.len() && positions.iter().any(|k| range.contains(k));
            let colour = if hit { if selected { theme::selection_hit() } else { theme::accent() } } else { theme::text() };
            x += panel::text(p, x, title_y, piece, colour, hit || answer, title_size, s);
        }
        if !entry.subtitle.is_empty() {
            let sub = panel::fit(&entry.subtitle, room, false, 12, s);
            panel::text(p, left, rect.top + s.px(25), &sub, if selected { theme::selection_dim() } else { theme::text_dim() }, false, 12, s);
        }
    }

    fn paint_question(&self, p: &mut Painter<'_>, question: &Question) {
        let s = self.scale;
        let list = self.list_rect();
        let text = question.action.confirm.clone().unwrap_or_default();
        let lines = panel::wrap(&text, list.width() - s.px(4 * PAD), panel::TEXT, s);
        let mut y = list.top + s.px(14);
        panel::text(p, list.left + s.px(2 * PAD), y, &question.title, theme::text(), true, 14, s);
        y += s.px(24);
        for line in lines.iter().take(3) {
            panel::text(p, list.left + s.px(2 * PAD), y, line, theme::text(), false, panel::TEXT, s);
            y += s.px(18);
        }
        // The two answers, as buttons.
        let go = format!("{}  (Enter)", question.action.label);
        let w = panel::width(&go, true, panel::TEXT, s) + s.px(24);
        let b = Rect::sized(list.right - s.px(2 * PAD) - w, list.bottom - s.px(40), w, s.px(28));
        theme::rounded(p, b, s.px(6), theme::accent_strong());
        panel::text(p, b.left + s.px(12), b.top + s.px(7), &go, 0xFFFFFF, true, panel::TEXT, s);
        let cancel = "Cancel  (Esc)";
        let cw = panel::width(cancel, false, panel::TEXT, s) + s.px(24);
        let c = Rect::sized(b.left - s.px(10) - cw, b.top, cw, b.height());
        theme::rounded_box(p, c, s.px(6), theme::raised(), theme::border());
        panel::text(p, c.left + s.px(12), c.top + s.px(7), cancel, theme::text(), false, panel::TEXT, s);
    }

    /// The legend: what Enter does for the selected result, the action
    /// panel, closing.
    pub fn legend(&self) -> (String, String) {
        if self.question.is_some() {
            return (String::from("Enter  Go on"), String::from("Esc  Cancel"));
        }
        if self.panel.is_some() {
            return (String::from("Enter  Do it"), String::from("Esc  Back"));
        }
        if let Some((note, _)) = &self.note {
            return (note.clone(), String::from("Esc  Close"));
        }
        let left = match self.selected_entry() {
            Some(entry) => {
                let mut parts = Vec::new();
                if let Some(a) = entry.actions.first() {
                    parts.push(format!("Enter  {}", a.label));
                }
                if let Some(a) = entry.actions.get(1) {
                    parts.push(format!("Ctrl+Enter  {}", a.label));
                }
                parts.join("     ")
            }
            None => format!("{}  opens this", self.hotkey),
        };
        (left, String::from("Ctrl+K  Actions     Esc  Close"))
    }

    fn paint_footer(&self, p: &mut Painter<'_>) {
        let s = self.scale;
        let f = self.footer_rect();
        p.hline(f.left + 1, f.right - 1, f.top, theme::border());
        let (left, right) = self.legend();
        let y = f.top + (f.height() - s.px(14)) / 2;
        let rw = panel::width(&right, false, 12, s);
        panel::text(p, f.right - s.px(PAD + 4) - rw, y, &right, theme::text_dim(), false, 12, s);
        let left = panel::fit(&left, f.width() - rw - s.px(3 * PAD + 8), false, 12, s);
        let colour = match &self.note {
            Some((_, true)) if self.question.is_none() && self.panel.is_none() => theme::error(),
            Some(_) if self.question.is_none() && self.panel.is_none() => theme::text(),
            _ => theme::text_dim(),
        };
        panel::text(p, f.left + s.px(PAD + 4), y, &left, colour, false, 12, s);
    }

    fn paint_panel(&self, p: &mut Painter<'_>) {
        let s = self.scale;
        let (Some((rect, rows)), Some(entry), Some(at)) = (self.panel_rects(), self.selected_entry(), self.panel) else { return };
        theme::rounded(p, Rect::new(rect.left + s.px(2), rect.top + s.px(3), rect.right + s.px(2), rect.bottom + s.px(4)), s.px(8), 0x050506);
        theme::rounded_box(p, rect, s.px(8), theme::raised(), theme::border());
        let title = panel::fit(&entry.title, rect.width() - s.px(24), true, 12, s);
        panel::text(p, rect.left + s.px(12), rect.top + s.px(12), &title, theme::text_dim(), true, 12, s);
        for (i, (row, action)) in rows.iter().zip(&entry.actions).enumerate() {
            if i == at {
                theme::rounded(p, *row, s.px(5), theme::selection());
            }
            let kw = if action.keys.is_empty() { 0 } else { panel::width(action.keys, false, 12, s) };
            let label = panel::fit(&action.label, row.width() - kw - s.px(28), false, panel::TEXT, s);
            panel::text(p, row.left + s.px(8), row.top + s.px(7), &label, theme::text(), false, panel::TEXT, s);
            if kw > 0 {
                panel::text(p, row.right - s.px(8) - kw, row.top + s.px(8), action.keys, if i == at { theme::text() } else { theme::text_dim() }, false, 12, s);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::super::icons::Builtin;
    use super::super::model::System;
    use super::super::rank::{self, Shown};
    use super::*;

    fn entry(title: &str, actions: Vec<Action>) -> Entry {
        let mut e = Entry::new(format!("id:{title}"), Kind::Program, title, Icon::Builtin(Builtin::Program));
        e.actions = actions;
        e
    }

    fn shown(e: Entry) -> Shown {
        Shown { entry: e, score: 0, positions: Vec::new(), learned: 0 }
    }

    fn launcher() -> Launcher {
        let mut l = Launcher::new((1024, 768), Scale::NORMAL, "Alt+Space");
        let open = |t: &str| Action::new("Open", Do::Open(vec![t.into()])).keys("Enter");
        let actions = |t: &str| vec![open(t), Action::new("Open file location", Do::ShowInFolder(vec![t.into()])).keys("Ctrl+Enter"), Action::new("Open as administrator", Do::OpenAsAdmin(vec![t.into()])).keys("Ctrl+Shift+Enter"), Action::new("Copy path", Do::Copy(format!("C:\\{t}"))).keys("Ctrl+Shift+C")];
        let results = vec![shown(entry("Firefox", actions("FF"))), shown(entry("Notepad", actions("NP")))];
        let off = entry("Shut down", vec![Action::new("Shut down", Do::System(System::ShutDown)).confirm("Shut down the computer?")]);
        l.show(rank::list(Vec::new(), results, vec![shown(off)], Vec::new()));
        l
    }

    fn ran(outcome: Outcome) -> (Do, String) {
        match outcome {
            Outcome::Run { action, id, .. } => (action.act, id),
            other => panic!("ran nothing: {other:?}"),
        }
    }

    fn mods(ctrl: bool, shift: bool) -> Mods {
        Mods { ctrl, shift, ..Mods::default() }
    }

    #[test]
    fn typing_lists_again_and_the_first_result_is_selected() {
        let mut l = launcher();
        assert_eq!(l.selected_entry().unwrap().title, "Firefox");
        assert_eq!(l.key(Key::Char('f'), Mods::default()), Outcome::Query);
        assert_eq!(l.query(), "f");
        assert_eq!(l.key(Key::Char('x'), Mods::default()), Outcome::Query);
        assert_eq!(l.key(Key::Backspace, Mods::default()), Outcome::Query);
        assert_eq!(l.query(), "f");
        l.set_query("hello big world");
        assert_eq!(l.key(Key::Backspace, mods(true, false)), Outcome::Query);
        assert_eq!(l.query(), "hello big ");
        assert_eq!(l.key(Key::Escape, Mods::default()), Outcome::Close);
    }

    #[test]
    fn enter_ctrl_enter_and_the_other_shortcuts() {
        let mut l = launcher();
        assert_eq!(ran(l.key(Key::Enter, Mods::default())), (Do::Open(vec!["FF".into()]), "id:Firefox".into()));
        assert_eq!(ran(l.key(Key::Enter, mods(true, false))).0, Do::ShowInFolder(vec!["FF".into()]));
        assert_eq!(ran(l.key(Key::Enter, mods(true, true))).0, Do::OpenAsAdmin(vec!["FF".into()]));
        assert_eq!(ran(l.key(Key::Char('C'), mods(true, true))).0, Do::Copy("C:\\FF".into()));
        // Down, and Ctrl+2 runs the second.
        l.key(Key::Down, Mods::default());
        assert_eq!(l.selected_entry().unwrap().title, "Notepad");
        assert_eq!(ran(l.key(Key::Char('1'), mods(true, false))).0, Do::Open(vec!["FF".into()]));
        assert_eq!(ran(l.key(Key::Char('2'), mods(true, false))).0, Do::Open(vec!["NP".into()]));
        assert_eq!(l.key(Key::Char('9'), mods(true, false)), Outcome::Nothing);
        // The arrows stop at the ends and skip headings.
        for _ in 0..5 {
            l.key(Key::Down, Mods::default());
        }
        assert_eq!(l.selected_entry().unwrap().title, "Shut down");
        for _ in 0..5 {
            l.key(Key::Up, Mods::default());
        }
        assert_eq!(l.selected_entry().unwrap().title, "Firefox");
    }

    #[test]
    fn the_action_panel_lists_the_actions_and_runs_one() {
        let mut l = launcher();
        assert_eq!(l.key(Key::Tab, Mods::default()), Outcome::Redraw);
        assert_eq!(l.panel, Some(0));
        assert_eq!(l.spoken(), "Open, action 1 of 4, Enter");
        l.key(Key::Down, Mods::default());
        l.key(Key::Down, Mods::default());
        assert_eq!(l.spoken(), "Open as administrator, action 3 of 4, Ctrl+Shift+Enter");
        assert_eq!(ran(l.key(Key::Enter, Mods::default())).0, Do::OpenAsAdmin(vec!["FF".into()]));
        assert_eq!(l.panel, None);
        // Ctrl+K opens it, Esc closes it (not the launcher).
        l.key(Key::Char('k'), mods(true, false));
        assert!(l.panel.is_some());
        assert_eq!(l.key(Key::Escape, Mods::default()), Outcome::Redraw);
        assert!(l.panel.is_none());
        // Right at the end of the text opens it too; elsewhere it moves
        // the caret.
        l.set_query("ab");
        l.key(Key::Left, Mods::default());
        assert_eq!(l.key(Key::Right, Mods::default()), Outcome::Redraw);
        assert!(l.panel.is_none());
        l.key(Key::Right, Mods::default());
        assert!(l.panel.is_some());
        assert!(l.panel_rects().unwrap().1.len() == 4);
    }

    #[test]
    fn what_cannot_be_undone_is_asked_first() {
        let mut l = launcher();
        l.key(Key::End, Mods::default());
        for _ in 0..3 {
            l.key(Key::Down, Mods::default());
        }
        assert_eq!(l.selected_entry().unwrap().title, "Shut down");
        assert_eq!(l.key(Key::Enter, Mods::default()), Outcome::Redraw);
        assert!(l.question.is_some());
        assert_eq!(l.spoken(), "Shut down the computer? Enter to go on, Escape to cancel.");
        assert_eq!(l.legend().0, "Enter  Go on");
        // Esc cancels, back to the list.
        assert_eq!(l.key(Key::Escape, Mods::default()), Outcome::Redraw);
        assert!(l.question.is_none());
        l.key(Key::Enter, Mods::default());
        assert_eq!(ran(l.key(Key::Enter, Mods::default())), (Do::System(System::ShutDown), "id:Shut down".into()));
    }

    #[test]
    fn the_mouse_runs_results_and_a_click_outside_closes() {
        let mut l = launcher();
        let (row, rect) = l.row_rects().into_iter().find(|(i, _)| l.listing.at(*i).is_some_and(|s| s.entry.title == "Notepad")).unwrap();
        let (x, y) = (rect.left + 20, rect.top + 10);
        assert!(l.hover_at(x, y));
        assert_eq!(l.hover, Some(row));
        assert_eq!(ran(l.press(x, y)).0, Do::Open(vec!["NP".into()]));
        assert_eq!(l.press(2, 2), Outcome::Close);
    }

    #[test]
    fn what_an_action_did_shows_at_the_bottom_and_is_spoken_until_typing() {
        // #586: "Restored ..." after a restore, the launcher kept open.
        let mut l = launcher();
        l.note = Some((String::from("Restored \"a.txt\" to C:\\Docs."), false));
        assert_eq!(l.legend(), (String::from("Restored \"a.txt\" to C:\\Docs."), String::from("Esc  Close")));
        assert!(l.spoken().starts_with("Restored \"a.txt\" to C:\\Docs. Firefox, program, 1 of"));
        // A question or the action panel still say their own keys.
        l.key(Key::Tab, Mods::default());
        assert_eq!(l.legend().0, "Enter  Do it");
        l.key(Key::Escape, Mods::default());
        let mut surface = crate::win32::gfx::Surface::new(1024, 768, 24);
        let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
        l.paint(&mut Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() }, &|_| (icons::builtin(Builtin::Program), false));
        // Typing clears it.
        assert_eq!(l.key(Key::Char('x'), Mods::default()), Outcome::Query);
        assert!(l.note.is_none());
        let mut empty = Launcher::new((1024, 768), Scale::NORMAL, "Alt+Space");
        empty.note = Some((String::from("Emptied the Recycle Bin."), false));
        assert_eq!(empty.spoken(), "Emptied the Recycle Bin.");
    }

    #[test]
    fn it_says_the_selected_result_its_kind_and_place() {
        let mut l = launcher();
        assert_eq!(l.spoken(), "Firefox, program, 1 of 3");
        l.key(Key::Down, Mods::default());
        assert_eq!(l.spoken(), "Notepad, program, 2 of 3");
        let empty = Launcher::new((1024, 768), Scale::NORMAL, "Alt+Space");
        assert_eq!(empty.spoken(), "Launcher, type to search");
        assert_eq!(empty.legend().0, "Alt+Space  opens this");
    }

    #[test]
    fn it_sits_in_the_upper_middle_and_fits_small_screens() {
        let l = launcher();
        let r = l.rect();
        assert_eq!(r.left + r.width() / 2, 512);
        assert!(r.top < 768 / 3);
        let small = {
            let mut s = launcher();
            s.screen = (400, 300);
            s
        };
        let r = small.rect();
        assert!(r.left >= 0 && r.right <= 400 && r.bottom <= 300, "{r:?}");
        // Long listings scroll to keep the selection in view.
        let mut long = Launcher::new((1024, 500), Scale::NORMAL, "Alt+Space");
        let many: Vec<Shown> = (0..30).map(|i| shown(entry(&format!("Tool {i}"), vec![Action::new("Open", Do::Open(Vec::new()))]))).collect();
        long.show(rank::list(Vec::new(), many.clone(), many.into_iter().map(|mut s| { s.entry.kind = Kind::File; s.entry.id.push('f'); s }).collect(), Vec::new()));
        for _ in 0..12 {
            long.key(Key::Down, Mods::default());
        }
        let selected = long.selected.unwrap();
        assert!(long.row_rects().iter().any(|(i, _)| *i == selected));
        assert!(long.scroll > 0);
    }

    #[test]
    fn it_paints_every_state() {
        let mut surface = crate::win32::gfx::Surface::new(1024, 768, 24);
        let mut l = launcher();
        let draw = |l: &Launcher, surface: &mut crate::win32::gfx::Surface| {
            let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
            let mut p = Painter { surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
            l.paint(&mut p, &|_| (icons::builtin(Builtin::Program), false));
        };
        draw(&l, &mut surface);
        l.key(Key::Tab, Mods::default());
        draw(&l, &mut surface);
        l.panel = None;
        l.set_query("x");
        l.key(Key::End, Mods::default());
        l.show(Listing::default());
        draw(&l, &mut surface);
        let r = l.rect();
        // The window's face is drawn in the middle of the search box.
        assert_eq!(surface.get(r.left + r.width() / 2, r.top + 4), Some(theme::surface()));
    }
}
