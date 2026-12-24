//! The clipboard history panel (Win+V): Windows 11's panel and Raycast's
//! clipboard history in one. A search box, filters (All, Text, Links,
//! Images, Files), the list (pinned first, then the rest, newest first)
//! and, beside it, the selected item whole with where it came from and
//! when; a legend of the keys at the bottom. Keyboard first; the mouse
//! works too.
//!
//! Keys:
//!
//! - typing searches; Up, Down, Page Up, Page Down move (Home and End too
//!   while nothing is typed);
//! - Enter pastes into the window that had the keyboard, Shift+Enter
//!   pastes as plain text, Ctrl+Enter only copies, Ctrl+1 to Ctrl+9 paste
//!   the nth item;
//! - Ctrl+P pins or unpins, Delete removes (at the end of what is typed),
//!   Ctrl+Shift+Delete clears every unpinned item (asked first);
//! - Tab and Shift+Tab go through the filters;
//! - Ctrl+K, the menu key or Shift+F10 open the item's actions;
//! - Esc closes the actions or the question, then empties the search,
//!   then the panel.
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
use super::model::{self, Content, Filter, History, Item};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

// Sizes at 100 %.
const WIDTH: i32 = 640;
const HEIGHT: i32 = 470;
const SEARCH_H: i32 = 48;
const CHIPS_H: i32 = 36;
const FOOTER_H: i32 = 30;
const ROW_H: i32 = 52;
const HEADER_H: i32 = 24;
const LIST_W: i32 = 290;
const PAD: i32 = 10;
const THUMB: i32 = 36;
const BUTTON: i32 = 24;
const MENU_W: i32 = 290;
const MENU_ROW: i32 = 28;
/// Narrower than this, the preview goes and the list takes the width.
const PREVIEW_MIN: i32 = 520;

pub const PLACEHOLDER: &str = "Search clipboard history";

/// What the shell should do after a key or a click.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    Close,
    /// "Turn on" (the panel opened with the history off).
    TurnOn,
    /// Paste the item into the window that had the keyboard; `plain`: as
    /// plain text.
    Paste { id: u64, plain: bool },
    /// Put it on the clipboard only.
    Copy(u64),
    Pin(u64, bool),
    Delete(u64),
    /// Every unpinned item (asked already).
    ClearAll,
    /// Settings, Clipboard.
    Settings,
}

/// A row of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Header(&'static str),
    Item(u64),
}

/// The item's actions (the menu Ctrl+K opens), with their keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Paste,
    PastePlain,
    Copy,
    Pin,
    Delete,
    ClearAll,
    Settings,
}

impl Act {
    fn label(self, item: &Item) -> &'static str {
        match self {
            Self::Paste => "Paste",
            Self::PastePlain => "Paste as plain text",
            Self::Copy => "Copy",
            Self::Pin if item.pinned => "Unpin",
            Self::Pin => "Pin",
            Self::Delete => "Delete",
            Self::ClearAll => "Clear all unpinned",
            Self::Settings => "Clipboard settings",
        }
    }

    fn keys(self) -> &'static str {
        match self {
            Self::Paste => "Enter",
            Self::PastePlain => "Shift+Enter",
            Self::Copy => "Ctrl+Enter",
            Self::Pin => "Ctrl+P",
            Self::Delete => "Del",
            Self::ClearAll => "Ctrl+Shift+Del",
            Self::Settings => "",
        }
    }
}

/// The actions an item has.
pub fn acts(item: &Item) -> Vec<Act> {
    let mut out = vec![Act::Paste];
    if item.plain().is_some() && item.content != Content::Files {
        out.push(Act::PastePlain);
    }
    out.extend([Act::Copy, Act::Pin, Act::Delete, Act::ClearAll, Act::Settings]);
    out
}

/// A row's small buttons (shown while it is selected or under the
/// pointer).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowButton {
    Pin,
    Delete,
}

pub struct Panel {
    pub edit: Edit,
    pub filter: Filter,
    pub rows: Vec<Row>,
    /// The row selected (always an item's), if there are any.
    pub selected: Option<usize>,
    pub scroll: usize,
    pub hover: Option<usize>,
    /// The actions' menu, open, with its selected action.
    pub menu: Option<usize>,
    /// "Clear all unpinned items?" asked.
    pub asking: bool,
    /// Whether clipboard history is on; off, the panel says what it does
    /// and offers to turn it on.
    pub on: bool,
    /// A line for the user (pinning refused), until the next key.
    pub note: Option<String>,
    pub screen: (i32, i32),
    pub scale: Scale,
    /// Where the text caret (or the pointer) was, on the screen: the panel
    /// opens next to it.
    pub anchor: Option<Rect>,
    /// Now, seconds since 1970 (for "5 minutes ago").
    pub now: i64,
}

impl Panel {
    pub fn new(screen: (i32, i32), scale: Scale, anchor: Option<Rect>, on: bool, now: i64) -> Self {
        Self { edit: Edit::new("", false), filter: Filter::All, rows: Vec::new(), selected: None, scroll: 0, hover: None, menu: None, asking: false, on, note: None, screen, scale, anchor, now }
    }

    pub fn query(&self) -> &str {
        &self.edit.text
    }

    /// The selected item's id.
    pub fn selected_id(&self) -> Option<u64> {
        match self.rows.get(self.selected?)? {
            Row::Item(id) => Some(*id),
            Row::Header(_) => None,
        }
    }

    pub fn selected_item<'a>(&self, history: &'a History) -> Option<&'a Item> {
        history.get(self.selected_id()?)
    }

    /// The rows that are items, in order.
    pub fn items(&self) -> Vec<usize> {
        self.rows.iter().enumerate().filter(|(_, r)| matches!(r, Row::Item(_))).map(|(i, _)| i).collect()
    }

    /// List again for the search and the filter, keeping the selected
    /// item when it is still there (else the one that took its place).
    pub fn list(&mut self, history: &History) {
        let was = self.selected_id();
        let at = self.selected.map(|s| self.items().iter().position(|&i| i == s).unwrap_or(0));
        let (pinned, rest) = history.find(self.query(), self.filter);
        self.rows.clear();
        if !pinned.is_empty() {
            self.rows.push(Row::Header("Pinned"));
            self.rows.extend(pinned.into_iter().map(Row::Item));
        }
        if !rest.is_empty() {
            if !self.rows.is_empty() {
                self.rows.push(Row::Header("Recent"));
            }
            self.rows.extend(rest.into_iter().map(Row::Item));
        }
        let items = self.items();
        self.selected = was
            .and_then(|id| self.rows.iter().position(|r| *r == Row::Item(id)))
            .or_else(|| items.get(at.unwrap_or(0).min(items.len().saturating_sub(1))).copied());
        self.hover = None;
        let max = self.rows.len().saturating_sub(1);
        self.scroll = self.scroll.min(max);
        self.reveal();
    }

    // ── Layout ───────────────────────────────────────────────────────────

    fn px(&self, n: i32) -> i32 {
        self.scale.px(n)
    }

    /// The window: next to the anchor (under it, or over it when there is
    /// no room below), else in the middle; never off the screen or over
    /// the taskbar.
    pub fn rect(&self) -> Rect {
        let margin = self.px(8);
        let bottom_limit = self.screen.1 - super::super::taskbar_height();
        let w = self.px(WIDTH).min(self.screen.0 - 2 * margin).max(self.px(200));
        let full = if self.on { self.px(HEIGHT) } else { self.px(250) };
        let h = full.min(bottom_limit - 2 * margin).max(self.px(120));
        let (left, top) = match self.anchor {
            Some(a) => {
                let below = a.bottom + self.px(6);
                let top = if below + h <= bottom_limit - margin { below } else { a.top - self.px(6) - h };
                (a.left - self.px(16), top)
            }
            None => ((self.screen.0 - w) / 2, (bottom_limit - h) / 2),
        };
        let left = left.clamp(margin, (self.screen.0 - margin - w).max(margin));
        let top = top.clamp(margin, (bottom_limit - margin - h).max(margin));
        Rect::sized(left, top, w, h)
    }

    pub fn search_rect(&self) -> Rect {
        let r = self.rect();
        Rect::new(r.left, r.top, r.right, r.top + self.px(SEARCH_H))
    }

    /// Where the search box's text is (for drawing it and for presses in
    /// it): up to the "Win+V" at its right.
    pub fn search_look(&self) -> Look {
        let s = self.scale;
        let r = self.search_rect();
        let x = r.left + s.px(PAD + 32);
        let size = s.text(16);
        let h = crate::win32::user::face_height(size, false);
        let hint = panel::width("Win+V", false, 12, s);
        Look { x, y: r.top + (r.height() - h) / 2, width: r.right - s.px(PAD + 4) - hint - s.px(8) - x, size }
    }

    fn chips_top(&self) -> i32 {
        self.rect().top + self.px(SEARCH_H)
    }

    /// Each filter's chip.
    pub fn chip_rects(&self) -> Vec<(Filter, Rect)> {
        let s = self.scale;
        let mut x = self.rect().left + s.px(PAD);
        let top = self.chips_top() + s.px(6);
        Filter::ALL
            .iter()
            .map(|&f| {
                let w = panel::width(f.label(), false, 12, s) + s.px(20);
                let r = Rect::sized(x, top, w, s.px(24));
                x += w + s.px(6);
                (f, r)
            })
            .collect()
    }

    /// "Clear all", at the right of the filters.
    pub fn clear_rect(&self) -> Rect {
        let s = self.scale;
        let w = panel::link_width("Clear all", s);
        Rect::sized(self.rect().right - s.px(PAD) - w, self.chips_top() + s.px(6), w, s.px(24))
    }

    fn body(&self) -> Rect {
        let r = self.rect();
        Rect::new(r.left, self.chips_top() + self.px(CHIPS_H), r.right, r.bottom - self.px(FOOTER_H))
    }

    fn has_preview(&self) -> bool {
        self.rect().width() >= self.px(PREVIEW_MIN)
    }

    pub fn list_rect(&self) -> Rect {
        let b = self.body();
        if self.has_preview() {
            Rect::new(b.left, b.top, b.left + self.px(LIST_W), b.bottom)
        } else {
            b
        }
    }

    pub fn preview_rect(&self) -> Option<Rect> {
        let b = self.body();
        self.has_preview().then(|| Rect::new(b.left + self.px(LIST_W), b.top, b.right, b.bottom))
    }

    fn footer_rect(&self) -> Rect {
        let r = self.rect();
        Rect::new(r.left, r.bottom - self.px(FOOTER_H), r.right, r.bottom)
    }

    fn row_h(&self, row: &Row) -> i32 {
        match row {
            Row::Header(_) => self.px(HEADER_H),
            Row::Item(_) => self.px(ROW_H),
        }
    }

    /// Where each row shown is.
    pub fn row_rects(&self) -> Vec<(usize, Rect)> {
        let list = self.list_rect();
        let mut y = list.top + self.px(4);
        let mut out = Vec::new();
        for (index, row) in self.rows.iter().enumerate().skip(self.scroll) {
            let h = self.row_h(row);
            if y + h > list.bottom {
                break;
            }
            out.push((index, Rect::new(list.left + self.px(6), y, list.right - self.px(6), y + h)));
            y += h;
        }
        out
    }

    /// A row's small buttons: pin, then delete, at its right.
    pub fn row_buttons(&self, rect: Rect) -> [(RowButton, Rect); 2] {
        let b = self.px(BUTTON);
        let top = rect.top + (rect.height() - b) / 2;
        let delete = Rect::sized(rect.right - self.px(6) - b, top, b, b);
        let pin = Rect::sized(delete.left - self.px(4) - b, top, b, b);
        [(RowButton::Pin, pin), (RowButton::Delete, delete)]
    }

    /// The actions' menu and its rows.
    pub fn menu_rects(&self, history: &History) -> Option<(Rect, Vec<Rect>)> {
        self.menu?;
        let count = acts(self.selected_item(history)?).len() as i32;
        let r = self.rect();
        let w = self.px(MENU_W).min(r.width() - self.px(20));
        let h = self.px(MENU_ROW) * (count + 1) + self.px(12);
        let bottom = r.bottom - self.px(FOOTER_H) - self.px(4);
        let rect = Rect::new(r.right - w - self.px(8), (bottom - h).max(r.top + self.px(4)), r.right - self.px(8), bottom);
        let rows = (0..count).map(|i| {
            let top = rect.top + self.px(6) + self.px(MENU_ROW) * (i + 1);
            Rect::new(rect.left + self.px(6), top, rect.right - self.px(6), top + self.px(MENU_ROW))
        });
        Some((rect, rows.collect()))
    }

    /// The two buttons of the question or of the "turned off" page: the
    /// answer, then Cancel.
    pub fn answer_rects(&self) -> (Rect, Rect) {
        let s = self.scale;
        let r = self.rect();
        let bottom = r.bottom - s.px(FOOTER_H) - s.px(14);
        let go = if self.on { "Clear  (Enter)" } else { "Turn on  (Enter)" };
        let cancel = if self.on { "Cancel  (Esc)" } else { "Not now  (Esc)" };
        let gw = panel::width(go, true, panel::TEXT, s) + s.px(24);
        let cw = panel::width(cancel, false, panel::TEXT, s) + s.px(24);
        let g = Rect::sized(r.right - s.px(2 * PAD) - gw, bottom - s.px(28), gw, s.px(28));
        let c = Rect::sized(g.left - s.px(10) - cw, g.top, cw, g.height());
        (g, c)
    }

    /// Keep the selected row in view (its section's heading too when it
    /// is the first of it).
    fn reveal(&mut self) {
        let Some(selected) = self.selected else { return };
        let first = if selected > 0 && matches!(self.rows.get(selected - 1), Some(Row::Header(_))) { selected - 1 } else { selected };
        if first < self.scroll {
            self.scroll = first;
            return;
        }
        while self.scroll < selected && !self.row_rects().iter().any(|(i, _)| *i == selected) {
            self.scroll += 1;
        }
    }

    fn step(&mut self, by: i32) {
        let items = self.items();
        if items.is_empty() {
            return;
        }
        let at = self.selected.and_then(|s| items.iter().position(|&i| i == s)).unwrap_or(0) as i32;
        let next = (at + by).clamp(0, items.len() as i32 - 1) as usize;
        self.selected = Some(items[next]);
        self.reveal();
    }

    // ── Keys ─────────────────────────────────────────────────────────────

    /// What an action does for the selected item.
    fn act(&mut self, act: Act, history: &History) -> Outcome {
        let Some(item) = self.selected_item(history) else {
            return if act == Act::Settings { Outcome::Settings } else { Outcome::Nothing };
        };
        let id = item.id;
        match act {
            Act::Paste => Outcome::Paste { id, plain: false },
            Act::PastePlain if item.plain().is_some() => Outcome::Paste { id, plain: true },
            Act::PastePlain => Outcome::Nothing,
            Act::Copy => Outcome::Copy(id),
            Act::Pin => Outcome::Pin(id, !item.pinned),
            Act::Delete => Outcome::Delete(id),
            Act::ClearAll => self.ask_clear(history),
            Act::Settings => Outcome::Settings,
        }
    }

    fn ask_clear(&mut self, history: &History) -> Outcome {
        if history.items.iter().any(|i| !i.pinned) {
            self.asking = true;
            self.menu = None;
            Outcome::Redraw
        } else {
            self.note = Some(String::from("Nothing to clear: pinned items stay."));
            Outcome::Redraw
        }
    }

    fn open_menu(&mut self, history: &History) -> Outcome {
        if self.selected_item(history).is_some() {
            self.menu = Some(0);
            Outcome::Redraw
        } else {
            Outcome::Nothing
        }
    }

    /// A key, with the panel open.
    pub fn key(&mut self, key: Key, mods: Mods, history: &History) -> Outcome {
        self.note = None;
        if !self.on {
            return match key {
                Key::Enter | Key::Char(' ') => Outcome::TurnOn,
                Key::Escape => Outcome::Close,
                _ => Outcome::Nothing,
            };
        }
        if self.asking {
            return match key {
                Key::Enter | Key::Char('y' | 'Y') => {
                    self.asking = false;
                    Outcome::ClearAll
                }
                Key::Escape | Key::Char('n' | 'N') | Key::Backspace => {
                    self.asking = false;
                    Outcome::Redraw
                }
                _ => Outcome::Nothing,
            };
        }
        if let Some(at) = self.menu {
            let list = self.selected_item(history).map(acts).unwrap_or_default();
            match key {
                Key::Escape | Key::Left | Key::Tab | Key::Apps => self.menu = None,
                Key::Char('k' | 'K') if mods.ctrl => self.menu = None,
                Key::Up => self.menu = Some(at.saturating_sub(1)),
                Key::Down => self.menu = Some((at + 1).min(list.len().saturating_sub(1))),
                Key::Home => self.menu = Some(0),
                Key::End => self.menu = Some(list.len().saturating_sub(1)),
                Key::Enter => {
                    self.menu = None;
                    return match list.get(at) {
                        Some(&act) => self.act(act, history),
                        None => Outcome::Redraw,
                    };
                }
                _ => return Outcome::Nothing,
            }
            return Outcome::Redraw;
        }
        let empty = self.query().is_empty();
        match key {
            Key::Escape if !empty => {
                self.edit = Edit::new("", false);
                self.list(history);
            }
            Key::Escape => return Outcome::Close,
            Key::Up => self.step(-1),
            Key::Down => self.step(1),
            Key::PageUp => self.step(-5),
            Key::PageDown => self.step(5),
            Key::Home if empty => self.step(-10_000),
            Key::End if empty => self.step(10_000),
            Key::Enter if mods.ctrl => return self.act(Act::Copy, history),
            Key::Enter if mods.shift => return self.act(Act::PastePlain, history),
            Key::Enter => return self.act(Act::Paste, history),
            Key::Char(d @ '1'..='9') if mods.ctrl => {
                let n = d as usize - '1' as usize;
                let Some(&row) = self.items().get(n) else { return Outcome::Nothing };
                self.selected = Some(row);
                return self.act(Act::Paste, history);
            }
            Key::Char('p' | 'P') if mods.ctrl => return self.act(Act::Pin, history),
            Key::Char('k' | 'K') if mods.ctrl => return self.open_menu(history),
            Key::Apps => return self.open_menu(history),
            Key::F10 if mods.shift => return self.open_menu(history),
            Key::Delete if mods.ctrl && mods.shift => return self.ask_clear(history),
            Key::Delete if !mods.shift && !mods.ctrl && self.edit.caret() >= self.edit.text.len() && !self.edit.has_selection() => return self.act(Act::Delete, history),
            Key::Tab => {
                self.filter = self.filter.step(mods.shift);
                self.list(history);
            }
            key => {
                let before = self.edit.text.clone();
                if !self.edit.key(key, mods) {
                    return Outcome::Nothing;
                }
                if self.edit.text != before {
                    self.scroll = 0;
                    self.selected = None;
                    self.list(history);
                }
            }
        }
        Outcome::Redraw
    }

    // ── The mouse ────────────────────────────────────────────────────────

    fn row_at(&self, x: i32, y: i32) -> Option<(usize, Rect)> {
        self.row_rects().into_iter().find(|(i, r)| r.contains(x, y) && matches!(self.rows[*i], Row::Item(_)))
    }

    /// A press of the left button: a row pastes (its small buttons pin or
    /// delete), a filter filters, an action is done; outside, the panel
    /// closes.
    pub fn press(&mut self, x: i32, y: i32, history: &History) -> Outcome {
        self.note = None;
        if let Some((rect, rows)) = self.menu_rects(history) {
            if let Some(at) = rows.iter().position(|r| r.contains(x, y)) {
                self.menu = Some(at);
                return self.key(Key::Enter, Mods::default(), history);
            }
            if rect.contains(x, y) {
                return Outcome::Nothing;
            }
            self.menu = None;
            return Outcome::Redraw;
        }
        if !self.rect().contains(x, y) {
            return Outcome::Close;
        }
        if !self.on || self.asking {
            let (go, cancel) = self.answer_rects();
            if go.contains(x, y) {
                return self.key(Key::Enter, Mods::default(), history);
            }
            if cancel.contains(x, y) {
                return self.key(Key::Escape, Mods::default(), history);
            }
            return Outcome::Nothing;
        }
        if let Some((filter, _)) = self.chip_rects().into_iter().find(|(_, r)| r.contains(x, y)) {
            self.filter = filter;
            self.list(history);
            return Outcome::Redraw;
        }
        if self.clear_rect().contains(x, y) {
            return self.ask_clear(history);
        }
        if let Some((row, rect)) = self.row_at(x, y) {
            self.selected = Some(row);
            for (button, r) in self.row_buttons(rect) {
                if r.contains(x, y) {
                    return self.act(if button == RowButton::Pin { Act::Pin } else { Act::Delete }, history);
                }
            }
            return self.act(Act::Paste, history);
        }
        Outcome::Nothing
    }

    /// The right button on a row: its actions.
    pub fn context(&mut self, x: i32, y: i32, history: &History) -> Outcome {
        if !self.on || self.asking {
            return Outcome::Nothing;
        }
        match self.row_at(x, y) {
            Some((row, _)) => {
                self.selected = Some(row);
                self.open_menu(history)
            }
            None if !self.rect().contains(x, y) => Outcome::Close,
            None => Outcome::Nothing,
        }
    }

    pub fn hover_at(&mut self, x: i32, y: i32) -> bool {
        let hover = self.row_at(x, y).map(|(i, _)| i);
        let changed = hover != self.hover;
        self.hover = hover;
        changed
    }

    pub fn wheel(&mut self, lines: i32) {
        let max = self.rows.len().saturating_sub(1);
        self.scroll = (self.scroll as i32 - lines).clamp(0, max as i32) as usize;
    }

    // ── Speaking ─────────────────────────────────────────────────────────

    /// What a screen reader says: the selected item (its kind, whether it
    /// is pinned, its first line, where from, when, its place), or the
    /// action, the question, the page shown with the history off.
    pub fn spoken(&self, history: &History) -> String {
        if !self.on {
            return String::from("Clipboard history is off. Turn it on to keep what you copy and paste it again later. Enter turns it on, Escape closes.");
        }
        if self.asking {
            let n = history.items.iter().filter(|i| !i.pinned).count();
            return format!("Clear all {n} unpinned items? Pinned items stay. Enter to clear, Escape to cancel.");
        }
        let filter = if self.filter == Filter::All { String::new() } else { format!("{} only, ", self.filter.label()) };
        let Some(item) = self.selected_item(history) else {
            return if history.items.is_empty() {
                String::from("Clipboard history, nothing copied yet")
            } else if self.query().trim().is_empty() {
                format!("Clipboard history, {filter}nothing here")
            } else {
                format!("{filter}No clipboard items match {}", self.query())
            };
        };
        if let Some(at) = self.menu {
            let list = acts(item);
            if let Some(act) = list.get(at) {
                let keys = if act.keys().is_empty() { String::new() } else { format!(", {}", act.keys()) };
                return format!("{}{keys}, action {} of {}", act.label(item), at + 1, list.len());
            }
        }
        let items = self.items();
        let n = self.selected.and_then(|s| items.iter().position(|&i| i == s)).unwrap_or(0) + 1;
        let from = if item.source.is_empty() { String::new() } else { format!(", from {}", item.source) };
        let (word, title) = (item.content.word(), item.title());
        let pin = if item.pinned { ", pinned" } else { "" };
        // ("Image, 640 x 480" names its kind already.)
        let lead = match title.strip_prefix(word).filter(|rest| rest.starts_with(", ")) {
            Some(rest) => format!("{word}{pin}{rest}"),
            None => format!("{word}{pin}, {title}"),
        };
        format!("{filter}{lead}{from}, {}, {} of {}", model::ago(self.now, item.last).to_lowercase(), n, items.len())
    }

    /// The legend: what the keys do now.
    pub fn legend(&self, history: &History) -> (String, String) {
        if !self.on || self.asking {
            return (String::from(if self.on { "Enter  Clear" } else { "Enter  Turn on" }), String::from("Esc  Cancel"));
        }
        if self.menu.is_some() {
            return (String::from("Enter  Do it"), String::from("Esc  Back"));
        }
        let left = match self.selected_item(history) {
            Some(item) => {
                let mut parts = vec![String::from("Enter  Paste")];
                if item.plain().is_some() && item.content != Content::Files {
                    parts.push(String::from("Shift+Enter  As plain text"));
                }
                parts.push(String::from(if item.pinned { "Ctrl+P  Unpin" } else { "Ctrl+P  Pin" }));
                parts.push(String::from("Del  Delete"));
                parts.join("     ")
            }
            None => String::from("Tab  Filter"),
        };
        (left, String::from("Ctrl+K  Actions     Esc  Close"))
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    /// Draw it; `icon` gives an item's picture for the list (a file's
    /// icon), when it has no thumbnail.
    pub fn paint(&self, p: &mut Painter<'_>, history: &History, icon: &dyn Fn(&Item) -> Bitmap) {
        let s = self.scale;
        let r = self.rect();
        theme::rounded(p, Rect::new(r.left + s.px(2), r.top + s.px(4), r.right + s.px(2), r.bottom + s.px(6)), s.px(12), 0x050506);
        theme::rounded_box(p, r, s.px(12), theme::surface(), theme::border());
        if !self.on {
            self.paint_off(p);
        } else {
            self.paint_search(p);
            self.paint_chips(p, history);
            p.hline(r.left + 1, r.right - 1, self.chips_top() + s.px(CHIPS_H) - 1, theme::border());
            if self.asking {
                self.paint_question(p, history);
            } else {
                self.paint_list(p, history, icon);
                if let Some(preview) = self.preview_rect() {
                    p.vline(preview.left, preview.top, preview.bottom, theme::border());
                    if let Some(item) = self.selected_item(history) {
                        self.paint_preview(p, preview, item, icon);
                    }
                }
            }
        }
        self.paint_footer(p, history);
        if self.menu.is_some() {
            self.paint_menu(p, history);
        }
    }

    fn paint_search(&self, p: &mut Painter<'_>) {
        let s = self.scale;
        let r = self.search_rect();
        let (cx, cy) = (r.left + s.px(PAD + 12), r.top + r.height() / 2 - s.px(2));
        let lens = s.px(6);
        theme::rounded_box(p, Rect::new(cx - lens, cy - lens, cx + lens, cy + lens), lens, theme::surface(), theme::text_dim());
        theme::rounded(p, Rect::new(cx - lens + 2, cy - lens + 2, cx + lens - 2, cy + lens - 2), lens - 2, theme::surface());
        for i in 0..s.px(5) {
            p.hline(cx + lens - 2 + i, cx + lens + i, cy + lens - 2 + i, theme::text_dim());
        }
        let x = r.left + s.px(PAD + 32);
        let h = crate::win32::user::face_height(s.text(16), false);
        let y = r.top + (r.height() - h) / 2;
        let text = self.query();
        if text.is_empty() {
            panel::text(p, x, y, PLACEHOLDER, theme::text_dim(), false, 16, s);
            p.vline(x, y, y + h, theme::text());
        } else {
            self.edit.paint(p, &self.search_look(), theme::text(), true);
        }
        // Win+V, at the right: how it was opened, how it closes.
        let hint = "Win+V";
        let w = panel::width(hint, false, 12, s);
        panel::text(p, r.right - s.px(PAD + 4) - w, r.top + (r.height() - s.px(14)) / 2, hint, theme::text_dim(), false, 12, s);
        p.hline(r.left + 1, r.right - 1, r.bottom - 1, theme::border());
    }

    fn paint_chips(&self, p: &mut Painter<'_>, history: &History) {
        let s = self.scale;
        for (filter, rect) in self.chip_rects() {
            let on = filter == self.filter;
            panel::face(p, rect, on, false, s);
            let colour = if on { theme::on_accent() } else { theme::text() };
            let w = panel::width(filter.label(), on, 12, s);
            panel::text(p, rect.left + (rect.width() - w) / 2, rect.top + (rect.height() - s.px(14)) / 2, filter.label(), colour, on, 12, s);
        }
        let any = history.items.iter().any(|i| !i.pinned);
        let clear = self.clear_rect();
        if any {
            panel::link(p, clear, "Clear all", false, s);
        }
    }

    fn paint_list(&self, p: &mut Painter<'_>, history: &History, icon: &dyn Fn(&Item) -> Bitmap) {
        let s = self.scale;
        let list = self.list_rect();
        if self.rows.is_empty() {
            let hint = if history.items.is_empty() {
                String::from("Nothing copied yet. Copy text, a picture or files (Ctrl+C) and they show here.")
            } else if self.query().trim().is_empty() {
                format!("No {} in the history.", self.filter.label().to_lowercase())
            } else {
                format!("Nothing matches \"{}\".", self.query())
            };
            let mut y = list.top + s.px(16);
            for line in panel::wrap(&hint, list.width() - s.px(3 * PAD), panel::TEXT, s).iter().take(4) {
                panel::text(p, list.left + s.px(PAD + 6), y, line, theme::text_dim(), false, panel::TEXT, s);
                y += s.px(18);
            }
            return;
        }
        for (index, rect) in self.row_rects() {
            match &self.rows[index] {
                Row::Header(title) => {
                    panel::text(p, rect.left + s.px(8), rect.top + s.px(6), title, theme::text_dim(), true, 12, s);
                }
                Row::Item(id) => {
                    let Some(item) = history.get(*id) else { continue };
                    let selected = self.selected == Some(index);
                    let hot = self.hover == Some(index);
                    if selected {
                        theme::rounded(p, rect, s.px(6), theme::selection());
                    } else if hot {
                        theme::rounded(p, rect, s.px(6), theme::menu_hot());
                    }
                    self.paint_row(p, rect, item, selected, selected || hot, icon);
                }
            }
        }
        let shown = self.row_rects().len();
        if shown < self.rows.len() {
            let total = self.rows.len() as i32;
            let h = list.height();
            let thumb = (h * shown as i32 / total).max(s.px(16));
            let top = list.top + (h - thumb) * self.scroll as i32 / (total - shown as i32).max(1);
            theme::rounded(p, Rect::new(list.right - s.px(5), top, list.right - s.px(2), top + thumb), s.px(2), theme::scroll_thumb());
        }
    }

    /// The item's little picture: its thumbnail, a colour's swatch, or an
    /// icon; fitted in `size` at (x, y).
    fn paint_badge(&self, p: &mut Painter<'_>, x: i32, y: i32, size: i32, item: &Item, icon: &dyn Fn(&Item) -> Bitmap) {
        if let Some(thumb) = &item.thumb {
            draw_fitted(p, thumb, Rect::sized(x, y, size, size));
        } else if let Some(colour) = item.colour() {
            theme::rounded_box(p, Rect::sized(x + 2, y + 2, size - 4, size - 4), self.px(4), colour, theme::border());
        } else {
            let inner = size * 2 / 3;
            icons::draw(p, &icon(item), x + (size - inner) / 2, y + (size - inner) / 2, inner, false);
        }
    }

    fn paint_row(&self, p: &mut Painter<'_>, rect: Rect, item: &Item, selected: bool, buttons: bool, icon: &dyn Fn(&Item) -> Bitmap) {
        let s = self.scale;
        let size = s.px(THUMB);
        let ix = rect.left + s.px(6);
        self.paint_badge(p, ix, rect.top + (rect.height() - size) / 2, size, item, icon);
        let left = ix + size + s.px(10);
        let right = if buttons { self.row_buttons(rect)[0].1.left - s.px(4) } else if item.pinned { rect.right - s.px(24) } else { rect.right - s.px(8) };
        let title = panel::fit(&item.title(), right - left, false, 14, s);
        panel::text(p, left, rect.top + s.px(8), &title, theme::text(), false, 14, s);
        let when = model::ago(self.now, item.last);
        let sub = if item.source.is_empty() { when } else { format!("{}, {}", item.source, when.to_lowercase()) };
        let sub = panel::fit(&sub, right - left, false, 12, s);
        panel::text(p, left, rect.top + s.px(28), &sub, if selected { theme::selection_dim() } else { theme::text_dim() }, false, 12, s);
        if buttons {
            for (button, r) in self.row_buttons(rect) {
                theme::rounded(p, r, s.px(4), if selected { theme::selection_raised() } else { theme::raised() });
                match button {
                    RowButton::Pin => pin_glyph(p, r, item.pinned, s),
                    RowButton::Delete => cross_glyph(p, r, s),
                }
            }
        } else if item.pinned {
            pin_glyph(p, Rect::sized(rect.right - s.px(24), rect.top + (rect.height() - s.px(20)) / 2, s.px(20), s.px(20)), true, s);
        }
    }

    fn paint_preview(&self, p: &mut Painter<'_>, area: Rect, item: &Item, icon: &dyn Fn(&Item) -> Bitmap) {
        let s = self.scale;
        let inner = Rect::new(area.left + s.px(14), area.top + s.px(10), area.right - s.px(14), area.bottom - s.px(8));
        // The details at the bottom: from, when, what.
        let mut facts: Vec<(&str, String)> = Vec::new();
        if !item.source.is_empty() {
            facts.push(("From", item.source.clone()));
        }
        let mut when = model::ago(self.now, item.last);
        if item.times > 1 {
            when.push_str(&format!(", copied {} times", item.times));
        }
        facts.push(("Copied", when));
        facts.push(("Content", item.details()));
        if item.pinned {
            facts.push(("Pinned", String::from("Kept when you restart")));
        }
        let line = s.px(18);
        let facts_top = inner.bottom - line * facts.len() as i32;
        p.hline(inner.left, inner.right, facts_top - s.px(8), theme::border());
        let label_w = s.px(64);
        for (n, (label, value)) in facts.iter().enumerate() {
            let y = facts_top + line * n as i32;
            panel::text(p, inner.left, y, label, theme::text_dim(), false, 12, s);
            let value = panel::fit(value, inner.width() - label_w, false, 12, s);
            panel::text(p, inner.left + label_w, y, &value, theme::text(), false, 12, s);
        }
        let room = Rect::new(inner.left, inner.top, inner.right, facts_top - s.px(16));
        match item.content {
            Content::Image => {
                if let Some(thumb) = &item.thumb {
                    // Never more than twice the thumbnail's size.
                    let (w, h) = (room.width().min(thumb.width * 2), room.height().min(thumb.height * 2));
                    draw_fitted(p, thumb, Rect::sized(room.left + (room.width() - w) / 2, room.top, w, h));
                }
            }
            Content::Files => {
                let mut y = room.top;
                for path in &item.files {
                    if y + line > room.bottom {
                        let more = format!("and {} more", item.files.len() - item.files.iter().position(|f| f == path).unwrap_or(0));
                        panel::text(p, room.left, y, &more, theme::text_dim(), false, 12, s);
                        break;
                    }
                    let one = item.file(path);
                    icons::draw(p, &icon(&one), room.left, y, s.px(16), false);
                    let shown = panel::fit(path, room.width() - s.px(22), false, panel::TEXT, s);
                    panel::text(p, room.left + s.px(22), y, &shown, theme::text(), false, panel::TEXT, s);
                    y += line + s.px(4);
                }
            }
            Content::Text | Content::Link => {
                let mut y = room.top;
                if let Some(colour) = item.colour() {
                    theme::rounded_box(p, Rect::sized(room.left, y, s.px(56), s.px(56)), s.px(6), colour, theme::border());
                    y += s.px(64);
                }
                let colour = if item.content == Content::Link { theme::accent() } else { theme::text() };
                let mut lines: Vec<String> = Vec::new();
                for raw in item.text.split('\n') {
                    let raw = raw.replace('\t', "    ");
                    if raw.is_empty() {
                        lines.push(String::new());
                        continue;
                    }
                    for piece in panel::wrap(&raw, room.width(), panel::TEXT, s) {
                        // A word longer than the line is cut.
                        lines.push(panel::fit(&piece, room.width(), false, panel::TEXT, s));
                    }
                    if lines.len() > 200 {
                        break;
                    }
                }
                let fits = ((room.bottom - y) / line).max(1) as usize;
                let cut = lines.len() > fits;
                for (n, text) in lines.iter().take(if cut { fits - 1 } else { fits }).enumerate() {
                    panel::text(p, room.left, y + line * n as i32, text, colour, false, panel::TEXT, s);
                }
                if cut {
                    let more = format!("... {} more lines", lines.len() - (fits - 1));
                    panel::text(p, room.left, y + line * (fits as i32 - 1), &more, theme::text_dim(), false, 12, s);
                }
            }
        }
    }

    fn paint_off(&self, p: &mut Painter<'_>) {
        let s = self.scale;
        let r = self.rect();
        let left = r.left + s.px(2 * PAD);
        let width = r.width() - s.px(4 * PAD);
        let mut y = r.top + s.px(18);
        panel::text(p, left, y, "Clipboard history is off", theme::text(), true, 16, s);
        y += s.px(30);
        let text = "Turn it on to keep the last 25 things you copy (text, pictures and files) and paste any of them again with Win+V. Pin what you use often: pinned items are kept when you restart, the rest are cleared. What you copy never leaves this computer, and copies a program marks private, such as a password manager's, are never kept.";
        for line in panel::wrap(text, width, panel::TEXT, s) {
            panel::text(p, left, y, &line, theme::text(), false, panel::TEXT, s);
            y += s.px(18);
        }
        self.paint_answers(p, "Turn on  (Enter)", "Not now  (Esc)");
    }

    fn paint_question(&self, p: &mut Painter<'_>, history: &History) {
        let s = self.scale;
        let body = self.body();
        let left = body.left + s.px(2 * PAD);
        let n = history.items.iter().filter(|i| !i.pinned).count();
        let pinned = history.pinned_count();
        panel::text(p, left, body.top + s.px(16), "Clear all unpinned items?", theme::text(), true, 14, s);
        let detail = format!("{n} item{} will go{}. This cannot be undone.", if n == 1 { "" } else { "s" }, if pinned > 0 { format!("; the {pinned} pinned stay") } else { String::new() });
        let mut y = body.top + s.px(42);
        for line in panel::wrap(&detail, body.width() - s.px(4 * PAD), panel::TEXT, s) {
            panel::text(p, left, y, &line, theme::text(), false, panel::TEXT, s);
            y += s.px(18);
        }
        self.paint_answers(p, "Clear  (Enter)", "Cancel  (Esc)");
    }

    fn paint_answers(&self, p: &mut Painter<'_>, go: &str, cancel: &str) {
        let s = self.scale;
        let (g, c) = self.answer_rects();
        theme::rounded(p, g, s.px(6), theme::accent_strong());
        panel::text(p, g.left + s.px(12), g.top + s.px(7), go, 0xFFFFFF, true, panel::TEXT, s);
        theme::rounded_box(p, c, s.px(6), theme::raised(), theme::border());
        panel::text(p, c.left + s.px(12), c.top + s.px(7), cancel, theme::text(), false, panel::TEXT, s);
    }

    fn paint_footer(&self, p: &mut Painter<'_>, history: &History) {
        let s = self.scale;
        let f = self.footer_rect();
        p.hline(f.left + 1, f.right - 1, f.top, theme::border());
        let (left, right) = self.legend(history);
        let y = f.top + (f.height() - s.px(14)) / 2;
        let rw = panel::width(&right, false, 12, s);
        panel::text(p, f.right - s.px(PAD + 4) - rw, y, &right, theme::text_dim(), false, 12, s);
        let (left, colour) = match &self.note {
            Some(note) => (note.clone(), theme::error()),
            None => (left, theme::text_dim()),
        };
        let left = panel::fit(&left, f.width() - rw - s.px(3 * PAD + 8), false, 12, s);
        panel::text(p, f.left + s.px(PAD + 4), y, &left, colour, false, 12, s);
    }

    fn paint_menu(&self, p: &mut Painter<'_>, history: &History) {
        let s = self.scale;
        let (Some((rect, rows)), Some(item), Some(at)) = (self.menu_rects(history), self.selected_item(history), self.menu) else { return };
        theme::rounded(p, Rect::new(rect.left + s.px(2), rect.top + s.px(3), rect.right + s.px(2), rect.bottom + s.px(4)), s.px(8), 0x050506);
        theme::rounded_box(p, rect, s.px(8), theme::raised(), theme::border());
        let title = panel::fit(&item.title(), rect.width() - s.px(24), true, 12, s);
        panel::text(p, rect.left + s.px(12), rect.top + s.px(12), &title, theme::text_dim(), true, 12, s);
        for (i, (row, act)) in rows.iter().zip(acts(item)).enumerate() {
            if i == at {
                theme::rounded(p, *row, s.px(5), theme::selection());
            }
            let keys = act.keys();
            let kw = if keys.is_empty() { 0 } else { panel::width(keys, false, 12, s) };
            let label = panel::fit(act.label(item), row.width() - kw - s.px(28), false, panel::TEXT, s);
            panel::text(p, row.left + s.px(8), row.top + s.px(6), &label, theme::text(), false, panel::TEXT, s);
            if kw > 0 {
                panel::text(p, row.right - s.px(8) - kw, row.top + s.px(7), keys, if i == at { theme::text() } else { theme::text_dim() }, false, 12, s);
            }
        }
    }
}

/// A picture drawn as large as fits in `rect`, keeping its shape,
/// centred.
pub fn draw_fitted(p: &mut Painter<'_>, image: &Bitmap, rect: Rect) {
    if image.width <= 0 || image.height <= 0 || rect.width() <= 0 || rect.height() <= 0 {
        return;
    }
    let (w, h) = if image.width * rect.height() >= image.height * rect.width() {
        (rect.width(), (image.height * rect.width() / image.width).max(1))
    } else {
        ((image.width * rect.height() / image.height).max(1), rect.height())
    };
    let (x0, y0) = (rect.left + (rect.width() - w) / 2, rect.top + (rect.height() - h) / 2);
    for dy in 0..h {
        let sy = dy * image.height / h;
        for dx in 0..w {
            let sx = dx * image.width / w;
            if let Some(rgb) = image.pixels[(sy * image.width + sx) as usize] {
                p.pixel(x0 + dx, y0 + dy, rgb);
            }
        }
    }
}

/// A pushpin: a round head on a short needle (filled when pinned).
fn pin_glyph(p: &mut Painter<'_>, r: Rect, pinned: bool, s: Scale) {
    let colour = if pinned { theme::accent() } else { theme::text() };
    let (cx, cy) = (r.left + r.width() / 2, r.top + r.height() / 2 - s.px(2));
    let head = s.px(4);
    let ring = Rect::new(cx - head, cy - head, cx + head, cy + head);
    if pinned {
        theme::rounded(p, ring, head, colour);
    } else {
        theme::rounded_box(p, ring, head, theme::raised(), colour);
    }
    let thick = (s.0 / 100).max(1);
    p.fill(Rect::new(cx - thick / 2, cy + head, cx - thick / 2 + thick, cy + head + s.px(5)), colour);
}

/// An X, for Delete.
fn cross_glyph(p: &mut Painter<'_>, r: Rect, s: Scale) {
    let (cx, cy) = (r.left + r.width() / 2, r.top + r.height() / 2);
    let arm = s.px(4);
    let thick = (s.0 / 100).max(1);
    for i in -arm..=arm {
        for t in 0..thick {
            p.pixel(cx + i + t, cy + i, theme::text());
            p.pixel(cx + i + t, cy - i, theme::text());
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::model::Observed;
    use super::*;
    use crate::win32::clipboard::{ClipFormat, CF_DIB, CF_TEXT, CF_UNICODETEXT};

    fn text(text: &str) -> Vec<(ClipFormat, Vec<u8>)> {
        let mut unicode: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        unicode.extend([0, 0]);
        let mut ansi = crate::win32::unicode::string_to_ansi(text);
        ansi.push(0);
        vec![(ClipFormat::Standard(CF_UNICODETEXT), unicode), (ClipFormat::Standard(CF_TEXT), ansi)]
    }

    fn picture() -> Vec<(ClipFormat, Vec<u8>)> {
        let surface = crate::win32::gfx::Surface::new(8, 6, 24);
        vec![(ClipFormat::Standard(CF_DIB), crate::win32::clipboard::surface_to_dib(&surface))]
    }

    /// Three copies, the first pinned: (history, ids newest first).
    fn history() -> (History, [u64; 3]) {
        let mut h = History::default();
        let id = |o: Observed| match o {
            Observed::New(id) => id,
            other => panic!("{other:?}"),
        };
        let a = id(h.observe(&text("Alpha"), "Notepad", 100));
        let b = id(h.observe(&picture(), "Paint", 200));
        let c = id(h.observe(&text("https://example.com"), "Firefox", 290));
        h.pin(a, true).unwrap();
        (h, [c, b, a])
    }

    fn panel(h: &History) -> Panel {
        let mut p = Panel::new((1024, 768), Scale::NORMAL, None, true, 300);
        p.list(h);
        p
    }

    fn mods(ctrl: bool, shift: bool) -> Mods {
        Mods { ctrl, shift, ..Mods::default() }
    }

    #[test]
    fn pinned_first_then_the_rest_newest_first() {
        let (h, [c, b, a]) = history();
        let p = panel(&h);
        assert_eq!(p.rows, vec![Row::Header("Pinned"), Row::Item(a), Row::Header("Recent"), Row::Item(c), Row::Item(b)]);
        assert_eq!(p.selected_id(), Some(a));
        assert_eq!(p.spoken(&h), "Text, pinned, Alpha, from Notepad, 3 minutes ago, 1 of 3");
    }

    #[test]
    fn enter_pastes_and_the_other_keys_do_what_they_say() {
        let (h, [c, b, a]) = history();
        let mut p = panel(&h);
        let none = Mods::default();
        assert_eq!(p.key(Key::Enter, none, &h), Outcome::Paste { id: a, plain: false });
        assert_eq!(p.key(Key::Enter, mods(false, true), &h), Outcome::Paste { id: a, plain: true });
        assert_eq!(p.key(Key::Enter, mods(true, false), &h), Outcome::Copy(a));
        assert_eq!(p.key(Key::Char('p'), mods(true, false), &h), Outcome::Pin(a, false));
        assert_eq!(p.key(Key::Delete, none, &h), Outcome::Delete(a));
        p.key(Key::Down, none, &h);
        assert_eq!(p.selected_id(), Some(c), "the heading is skipped");
        p.key(Key::Down, none, &h);
        assert_eq!(p.spoken(&h), "Image, 8 x 6, from Paint, 2 minutes ago, 3 of 3");
        // A picture has no plain text.
        assert_eq!(p.key(Key::Enter, mods(false, true), &h), Outcome::Nothing);
        assert_eq!(p.key(Key::Char('p'), mods(true, false), &h), Outcome::Pin(b, true));
        assert_eq!(p.key(Key::Char('2'), mods(true, false), &h), Outcome::Paste { id: c, plain: false });
        assert_eq!(p.key(Key::Char('9'), mods(true, false), &h), Outcome::Nothing);
        // Home and End while nothing is typed.
        p.key(Key::Home, none, &h);
        assert_eq!(p.selected_id(), Some(a));
        p.key(Key::End, none, &h);
        assert_eq!(p.selected_id(), Some(b));
    }

    #[test]
    fn typing_searches_tab_filters_and_esc_empties_then_closes() {
        let (h, [c, b, a]) = history();
        let mut p = panel(&h);
        let none = Mods::default();
        for ch in "fire".chars() {
            p.key(Key::Char(ch), none, &h);
        }
        assert_eq!(p.rows, vec![Row::Item(c)], "no headings for one section");
        // Delete inside the text edits it; at its end it deletes the item.
        p.key(Key::Left, none, &h);
        assert_eq!(p.key(Key::Delete, none, &h), Outcome::Redraw);
        assert_eq!(p.query(), "fir");
        assert_eq!(p.key(Key::Delete, none, &h), Outcome::Delete(c));
        p.key(Key::Char('x'), none, &h);
        assert!(p.rows.is_empty());
        assert_eq!(p.spoken(&h), "No clipboard items match firx");
        assert_eq!(p.key(Key::Escape, none, &h), Outcome::Redraw);
        assert_eq!(p.query(), "");
        assert_eq!(p.rows.len(), 5);
        p.key(Key::Tab, none, &h);
        assert_eq!(p.filter, Filter::Text);
        assert_eq!(p.items().len(), 2);
        p.key(Key::Tab, none, &h);
        p.key(Key::Tab, none, &h);
        assert_eq!(p.filter, Filter::Images);
        assert_eq!(p.rows, vec![Row::Item(b)]);
        assert!(p.spoken(&h).starts_with("Images only, Image"));
        p.key(Key::Tab, mods(false, true), &h);
        assert_eq!(p.filter, Filter::Links);
        assert_eq!(p.key(Key::Escape, none, &h), Outcome::Close);
        let _ = a;
    }

    #[test]
    fn the_actions_menu_and_clear_all_with_its_question() {
        let (h, [_, _, a]) = history();
        let mut p = panel(&h);
        let none = Mods::default();
        assert_eq!(p.key(Key::Char('k'), mods(true, false), &h), Outcome::Redraw);
        assert_eq!(p.spoken(&h), "Paste, Enter, action 1 of 7");
        p.key(Key::Down, none, &h);
        assert_eq!(p.spoken(&h), "Paste as plain text, Shift+Enter, action 2 of 7");
        p.key(Key::Down, none, &h);
        p.key(Key::Down, none, &h);
        assert_eq!(p.spoken(&h), "Unpin, Ctrl+P, action 4 of 7");
        assert_eq!(p.key(Key::Enter, none, &h), Outcome::Pin(a, false));
        assert!(p.menu.is_none());
        // The menu key opens it too; Esc closes it, not the panel.
        p.key(Key::Apps, none, &h);
        assert!(p.menu.is_some());
        assert_eq!(p.key(Key::Escape, none, &h), Outcome::Redraw);
        assert!(p.menu.is_none());
        // Clear all asks first; Esc keeps everything.
        assert_eq!(p.key(Key::Delete, mods(true, true), &h), Outcome::Redraw);
        assert!(p.asking);
        assert_eq!(p.spoken(&h), "Clear all 2 unpinned items? Pinned items stay. Enter to clear, Escape to cancel.");
        assert_eq!(p.legend(&h).0, "Enter  Clear");
        assert_eq!(p.key(Key::Escape, none, &h), Outcome::Redraw);
        assert!(!p.asking);
        p.key(Key::Delete, mods(true, true), &h);
        assert_eq!(p.key(Key::Enter, none, &h), Outcome::ClearAll);
        // With only pinned items there is nothing to ask.
        let mut only = History::default();
        let Observed::New(id) = only.observe(&text("x"), "", 0) else { panic!() };
        only.pin(id, true).unwrap();
        let mut q = panel(&only);
        q.key(Key::Delete, mods(true, true), &only);
        assert!(!q.asking);
        assert!(q.note.as_deref().unwrap().contains("pinned"));
    }

    #[test]
    fn turned_off_it_explains_and_offers_to_turn_on() {
        let h = History::default();
        let mut p = Panel::new((1024, 768), Scale::NORMAL, None, false, 0);
        assert!(p.spoken(&h).starts_with("Clipboard history is off."));
        assert_eq!(p.legend(&h).0, "Enter  Turn on");
        assert_eq!(p.key(Key::Char('a'), Mods::default(), &h), Outcome::Nothing);
        assert_eq!(p.key(Key::Enter, Mods::default(), &h), Outcome::TurnOn);
        let (go, cancel) = p.answer_rects();
        assert_eq!(p.press(go.left + 4, go.top + 4, &h), Outcome::TurnOn);
        assert_eq!(p.press(cancel.left + 4, cancel.top + 4, &h), Outcome::Close);
        assert_eq!(p.key(Key::Escape, Mods::default(), &h), Outcome::Close);
    }

    #[test]
    fn the_mouse_pastes_pins_deletes_filters_and_a_click_outside_closes() {
        let (h, [c, b, a]) = history();
        let mut p = panel(&h);
        let row = |p: &Panel, id: u64| p.row_rects().into_iter().find(|(i, _)| p.rows[*i] == Row::Item(id)).unwrap().1;
        let r = row(&p, c);
        assert!(p.hover_at(r.left + 60, r.top + 10));
        assert_eq!(p.press(r.left + 60, r.top + 10, &h), Outcome::Paste { id: c, plain: false });
        let [(_, pin), (_, delete)] = p.row_buttons(row(&p, b));
        assert_eq!(p.press(pin.left + 2, pin.top + 2, &h), Outcome::Pin(b, true));
        assert_eq!(p.press(delete.left + 2, delete.top + 2, &h), Outcome::Delete(b));
        let (_, images) = p.chip_rects()[3];
        assert_eq!(p.press(images.left + 2, images.top + 2, &h), Outcome::Redraw);
        assert_eq!(p.filter, Filter::Images);
        p.filter = Filter::All;
        p.list(&h);
        // The right button: the item's actions.
        let r = row(&p, a);
        assert_eq!(p.context(r.left + 60, r.top + 10, &h), Outcome::Redraw);
        assert!(p.menu.is_some());
        let (_, rows) = p.menu_rects(&h).unwrap();
        assert_eq!(p.press(rows[2].left + 2, rows[2].top + 2, &h), Outcome::Copy(a));
        let clear = p.clear_rect();
        p.press(clear.left + 2, clear.top + 2, &h);
        assert!(p.asking);
        assert_eq!(p.press(1, 1, &h), Outcome::Close);
    }

    #[test]
    fn it_opens_by_the_caret_and_stays_on_the_screen_at_any_scale() {
        let (h, _) = history();
        let mut p = panel(&h);
        let middle = p.rect();
        assert_eq!(middle.left + middle.width() / 2, 512);
        p.anchor = Some(Rect::sized(300, 200, 2, 16));
        let r = p.rect();
        assert_eq!(r.top, 222, "under the caret");
        assert!(r.left <= 300);
        // Near the bottom: over it instead.
        p.anchor = Some(Rect::sized(900, 700, 2, 16));
        let r = p.rect();
        assert!(r.bottom <= 700 && r.right <= 1024 - 8, "{r:?}");
        // A small screen at 200 %: inside it, the preview gone.
        let mut big = Panel::new((800, 600), Scale(200), None, true, 300);
        big.list(&h);
        let r = big.rect();
        assert!(r.left >= 0 && r.right <= 800 && r.bottom <= 600 - crate::win32::user::taskbar_height(), "{r:?}");
        assert!(big.preview_rect().is_none());
        assert!(!big.row_rects().is_empty());
        assert!(panel(&h).preview_rect().is_some());
    }

    #[test]
    fn it_paints_every_state() {
        let (h, _) = history();
        let mut surface = crate::win32::gfx::Surface::new(1024, 768, 24);
        let draw = |p: &Panel, surface: &mut crate::win32::gfx::Surface| {
            let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
            let mut painter = Painter { surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
            p.paint(&mut painter, &h, &|_| icons::builtin(icons::Builtin::TextDocument));
        };
        let mut p = panel(&h);
        draw(&p, &mut surface);
        let r = p.rect();
        assert_eq!(surface.get(r.left + r.width() / 2, r.top + 3), Some(theme::surface()));
        // The selected row is drawn selected.
        let (_, row) = p.row_rects().into_iter().find(|(i, _)| Some(*i) == p.selected).unwrap();
        assert_eq!(surface.get(row.left + row.width() / 2, row.bottom - 3), Some(theme::selection()));
        p.key(Key::Down, Mods::default(), &h);
        p.key(Key::Down, Mods::default(), &h);
        draw(&p, &mut surface);
        p.menu = Some(0);
        draw(&p, &mut surface);
        p.menu = None;
        p.asking = true;
        draw(&p, &mut surface);
        let off = Panel::new((1024, 768), Scale(150), None, false, 0);
        draw(&off, &mut surface);
        let empty = Panel::new((1024, 768), Scale::NORMAL, None, true, 0);
        draw(&empty, &mut surface);
    }

    #[test]
    fn an_items_polish_letters_and_emoji_are_drawn_as_themselves_not_question_marks() {
        // #686: Firefox's copy of "Zażółć gęślą jaźń 😀" was kept whole but
        // drawn "Za?ó?? g??l? ja?? ??": the panel drew through the ANSI code
        // page.
        let painted = |copied: &str| {
            let mut h = History::default();
            let id = match h.observe(&text(copied), "Firefox", 100) {
                Observed::New(id) => id,
                other => panic!("{other:?}"),
            };
            let p = panel(&h);
            let mut surface = crate::win32::gfx::Surface::new(1024, 768, 24);
            {
                let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
                let mut painter = Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
                p.paint(&mut painter, &h, &|_| icons::builtin(icons::Builtin::TextDocument));
            }
            let (_, row) = p.row_rects()[0];
            (surface, row, h.get(id).unwrap().title())
        };
        let polish = "Za\u{17C}\u{F3}\u{142}\u{107} g\u{119}\u{15B}l\u{105} ja\u{17A}\u{144} \u{1F600}";
        let (surface, row, title) = painted(polish);
        assert_eq!(title, polish, "the item keeps the text whole");
        let (question, _, _) = painted("Za?\u{F3}?? g??l? ja?? ??");
        // The title's line: where the row draws it (see `paint_row`).
        let s = Scale::NORMAL;
        let left = row.left + s.px(6) + s.px(THUMB) + s.px(10);
        let top = row.top + s.px(8);
        let width = crate::shell::glyphs::width_sized(polish, false, s.text(14));
        let height = crate::win32::user::face_height(s.text(14), false);
        let strip = Rect::new(left, top, left + width, top + height);
        let pixels = |surface: &crate::win32::gfx::Surface| {
            (strip.top..strip.bottom).flat_map(|y| (strip.left..strip.right).map(move |x| (x, y))).map(|(x, y)| surface.get(x, y)).collect::<Vec<_>>()
        };
        assert_ne!(pixels(&surface), pixels(&question), "not the question marks of the ANSI code page");
        // And it is exactly the title drawn as Unicode: drawn again over its
        // background, nothing changes.
        let background = surface.get(strip.right + 2, strip.top).unwrap();
        let mut again = surface.clone();
        {
            let clip = crate::win32::gfx::Region::from_rect(again.bounds());
            let mut painter = Painter { surface: &mut again, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
            painter.fill(strip, background);
            panel::text(&mut painter, left, top, polish, theme::text(), false, 14, s);
        }
        assert_eq!(pixels(&again), pixels(&surface));
        // The emoji, at the end, has ink.
        let emoji_left = left + crate::shell::glyphs::width_sized("Za\u{17C}\u{F3}\u{142}\u{107} g\u{119}\u{15B}l\u{105} ja\u{17A}\u{144} ", false, s.text(14));
        let ink = (strip.top..strip.bottom).flat_map(|y| (emoji_left..strip.right).map(move |x| (x, y))).filter(|&(x, y)| surface.get(x, y) != Some(background)).count();
        assert!(ink > 20, "the emoji is drawn: {ink}");
    }
}
