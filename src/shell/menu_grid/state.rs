//! The Menu's state (#1797): which view shows (the pinned tiles, every
//! program, or what the search found), what is highlighted, how far the
//! lists are scrolled, and how the keys move the highlight. No drawing
//! and no files: the shell fills the lists (`menu_grid`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::layout::{Layout, COLUMNS};
use crate::shell::dock::Pin;
use crate::shell::icons::Builtin;
use crate::shell::popup::{Command, Item, Kind};
use crate::shell::volume::VolPath;
use crate::shell::Key;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Pinned,
    All,
    /// Something is typed: what it finds.
    Search,
}

/// What is highlighted (has the keyboard, or the pointer).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hot {
    /// The search box.
    Search,
    Tile(usize),
    /// "All programs" (in the pinned view) or "Back" (in the list).
    Switch,
    /// A row of the list or of what the search found.
    Row(usize),
    User,
    Documents,
    Power,
}

/// A program (or one of the shell's own) in the grid or the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// How it is pinned.
    pub pin: Pin,
    pub command: Command,
    /// The file its icon is read from (None: `builtin`).
    pub file: Option<VolPath>,
    pub builtin: Option<Builtin>,
    /// It starts a program: it can run as administrator.
    pub program: bool,
}

/// A row of every program's list: a letter over the names starting
/// with it, or a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Letter(String),
    Entry(Entry),
}

/// The list's letter rows and programs, `entries` sorted by name.
pub fn rows(entries: Vec<Entry>) -> Vec<Row> {
    let mut out = Vec::new();
    let mut letter = String::new();
    for entry in entries {
        let first = entry.name.chars().next().map(|c| if c.is_alphabetic() { c.to_uppercase().collect() } else { "#".to_owned() }).unwrap_or_default();
        if first != letter {
            letter = first.clone();
            out.push(Row::Letter(first));
        }
        out.push(Row::Entry(entry));
    }
    out
}

pub struct Panel {
    pub layout: Layout,
    pub view: View,
    pub query: String,
    pub hot: Hot,
    /// The highlight was moved by keys (it shows a ring).
    pub keyboard: bool,
    pub tiles: Vec<Entry>,
    pub all: Vec<Row>,
    /// What the search found (the Menu's old rows: the shell's commands,
    /// "Run ..." and "No programs found" among them).
    pub results: Vec<Item>,
    /// The first row of tiles, and of the list, in view.
    pub tile_scroll: usize,
    pub scroll: usize,
}

impl Panel {
    pub fn new(layout: Layout, tiles: Vec<Entry>, all: Vec<Row>) -> Self {
        let mut panel = Panel { layout, view: View::Pinned, query: String::new(), hot: Hot::Search, keyboard: false, tiles, all, results: Vec::new(), tile_scroll: 0, scroll: 0 };
        panel.fit();
        panel
    }

    /// Make the Menu as tall as what it shows (#1815): the pinned tiles'
    /// rows (one to [`super::layout::ROWS`]), or a list's whole height
    /// (it grows upwards, its bottom kept over the taskbar).
    pub fn fit(&mut self) {
        let rows = match self.view {
            View::Pinned => super::layout::rows_for(self.tiles.len()),
            _ => super::layout::ROWS,
        };
        self.layout = self.layout.with_rows(rows);
        let total = self.tiles.len().div_ceil(COLUMNS);
        self.tile_scroll = self.tile_scroll.min(total.saturating_sub(self.layout.rows));
    }

    /// How many rows the list in view has.
    pub fn list_len(&self) -> usize {
        match self.view {
            View::Pinned => 0,
            View::All => self.all.len(),
            View::Search => self.results.len(),
        }
    }

    /// Whether list row `n` can be highlighted.
    pub fn selectable(&self, n: usize) -> bool {
        match self.view {
            View::Pinned => false,
            View::All => matches!(self.all.get(n), Some(Row::Entry(_))),
            View::Search => self.results.get(n).is_some_and(|i| i.enabled && !matches!(i.kind, Kind::Separator)),
        }
    }

    fn first_row(&self) -> Option<usize> {
        (0..self.list_len()).find(|&n| self.selectable(n))
    }

    fn last_row(&self) -> Option<usize> {
        (0..self.list_len()).rev().find(|&n| self.selectable(n))
    }

    /// The first thing of the body: a tile or a row.
    fn first_body(&self) -> Option<Hot> {
        match self.view {
            View::Pinned => (!self.tiles.is_empty()).then_some(Hot::Tile(0)),
            _ => self.first_row().map(Hot::Row),
        }
    }

    fn last_body(&self) -> Option<Hot> {
        match self.view {
            View::Pinned => self.tiles.len().checked_sub(1).map(Hot::Tile),
            _ => self.last_row().map(Hot::Row),
        }
    }

    /// The search found `results`: the best match is highlighted (Enter
    /// starts it).
    pub fn set_results(&mut self, results: Vec<Item>) {
        self.results = results;
        self.view = if self.query.trim().is_empty() { View::Pinned } else { View::Search };
        self.fit();
        self.scroll = 0;
        self.hot = match self.view {
            View::Search => self.first_row().map_or(Hot::Search, Hot::Row),
            _ => Hot::Search,
        };
    }

    /// Show every program's list (`true`) or the pinned tiles.
    pub fn show_all(&mut self, all: bool) {
        self.view = if all { View::All } else { View::Pinned };
        self.scroll = 0;
        self.tile_scroll = 0;
        self.fit();
    }

    /// The tab order: the search box, the body, the switch, the band.
    fn order(&self) -> Vec<Hot> {
        let mut order = vec![Hot::Search];
        order.extend(self.first_body());
        if self.view != View::Search {
            order.push(Hot::Switch);
        }
        order.extend([Hot::User, Hot::Documents, Hot::Power]);
        order
    }

    /// A key that moves the highlight; whether it was one.
    pub fn navigate(&mut self, key: Key, shift: bool) -> bool {
        let next = match key {
            Key::Tab => {
                let order = self.order();
                let at = order.iter().position(|h| *h == self.hot).or_else(|| order.iter().position(|h| matches!((h, self.hot), (Hot::Tile(_), Hot::Tile(_)) | (Hot::Row(_), Hot::Row(_))))).unwrap_or(0);
                let n = order.len();
                Some(order[if shift { (at + n - 1) % n } else { (at + 1) % n }])
            }
            Key::Up | Key::Down | Key::Left | Key::Right | Key::Home | Key::End | Key::PageUp | Key::PageDown => self.arrow(key),
            _ => return false,
        };
        if let Some(hot) = next {
            self.hot = hot;
        }
        self.keyboard = true;
        self.follow();
        true
    }

    fn arrow(&self, key: Key) -> Option<Hot> {
        let footer = [Hot::User, Hot::Documents, Hot::Power];
        match (self.hot, key) {
            (Hot::Search, Key::Down | Key::Right) => self.first_body().or(Some(Hot::Switch).filter(|_| self.view != View::Search)),
            (Hot::Switch, Key::Down) => self.first_body(),
            (Hot::Switch, Key::Up | Key::Left) => Some(Hot::Search),
            (Hot::Tile(i), _) => {
                let n = self.tiles.len();
                Some(match key {
                    Key::Left if i > 0 => Hot::Tile(i - 1),
                    Key::Right if i + 1 < n => Hot::Tile(i + 1),
                    Key::Up if i >= COLUMNS => Hot::Tile(i - COLUMNS),
                    Key::Up => Hot::Search,
                    Key::Down if i + COLUMNS < n => Hot::Tile(i + COLUMNS),
                    // (From a full row above a shorter last one: its last.)
                    Key::Down if i / COLUMNS < (n - 1) / COLUMNS => Hot::Tile(n - 1),
                    Key::Down => Hot::User,
                    Key::Home => Hot::Tile(0),
                    Key::End => Hot::Tile(n - 1),
                    _ => Hot::Tile(i),
                })
            }
            (Hot::Row(r), _) => {
                let step = |from: usize, up: bool, times: usize| {
                    let mut at = from;
                    let mut moved = 0;
                    let mut n = from;
                    while moved < times {
                        n = if up { match n.checked_sub(1) { Some(n) => n, None => break } } else { n + 1 };
                        if n >= self.list_len() {
                            break;
                        }
                        if self.selectable(n) {
                            at = n;
                            moved += 1;
                        }
                    }
                    at
                };
                let page = self.layout.rows_shown().saturating_sub(1).max(1);
                Some(match key {
                    Key::Up if Some(r) == self.first_row() => if self.view == View::Search { Hot::Row(r) } else { Hot::Switch },
                    Key::Up => Hot::Row(step(r, true, 1)),
                    Key::Down if Some(r) == self.last_row() => Hot::User,
                    Key::Down => Hot::Row(step(r, false, 1)),
                    Key::PageUp => Hot::Row(step(r, true, page)),
                    Key::PageDown => Hot::Row(step(r, false, page)),
                    Key::Home => Hot::Row(self.first_row().unwrap_or(r)),
                    Key::End => Hot::Row(self.last_row().unwrap_or(r)),
                    _ => Hot::Row(r),
                })
            }
            (hot, Key::Left | Key::Right) if footer.contains(&hot) => {
                let at = footer.iter().position(|h| *h == hot).unwrap_or(0);
                Some(footer[if key == Key::Left { at.saturating_sub(1) } else { (at + 1).min(2) }])
            }
            (hot, Key::Up) if footer.contains(&hot) => self.last_body().or(Some(Hot::Search)),
            _ => None,
        }
    }

    /// Scroll so the highlight is in view.
    pub fn follow(&mut self) {
        match self.hot {
            Hot::Tile(i) => {
                let (row, rows) = (i / COLUMNS, self.layout.rows);
                if row < self.tile_scroll {
                    self.tile_scroll = row;
                } else if row >= self.tile_scroll + rows {
                    self.tile_scroll = row + 1 - rows;
                }
            }
            Hot::Row(r) => {
                let shown = self.layout.rows_shown();
                if r < self.scroll {
                    // (A letter right above shows with its first name.)
                    self.scroll = if r > 0 && !self.selectable(r - 1) && self.view == View::All { r - 1 } else { r };
                } else if r >= self.scroll + shown {
                    self.scroll = r + 1 - shown;
                }
            }
            _ => {}
        }
    }

    /// The wheel turned `lines` notches (up: positive) over the body.
    pub fn wheel(&mut self, lines: i32) {
        let step = |at: usize, max: usize| (at as i64 - lines as i64 * 3).clamp(0, max as i64) as usize;
        match self.view {
            View::Pinned => {
                let rows = self.tiles.len().div_ceil(COLUMNS);
                self.tile_scroll = (self.tile_scroll as i64 - lines as i64).clamp(0, rows.saturating_sub(self.layout.rows) as i64) as usize;
            }
            _ => self.scroll = step(self.scroll, self.list_len().saturating_sub(self.layout.rows_shown())),
        }
    }

    /// The tile at index `i` of `tiles`, if in view: its rectangle.
    pub fn tile_rect(&self, i: usize) -> Option<crate::win32::gfx::Rect> {
        let first = self.tile_scroll * COLUMNS;
        (i >= first && i < first + self.layout.tiles_shown()).then(|| self.layout.tile(i - first))
    }

    /// List row `n`, if in view: its rectangle.
    pub fn row_rect(&self, n: usize) -> Option<crate::win32::gfx::Rect> {
        (n >= self.scroll && n < self.scroll + self.layout.rows_shown() && n < self.list_len()).then(|| self.layout.row(n - self.scroll))
    }

    /// The label of the switch at the title's right.
    pub fn switch_label(&self) -> Option<&'static str> {
        match self.view {
            View::Pinned => Some("All programs"),
            View::All => Some("Back"),
            View::Search => None,
        }
    }

    /// What is at a point (the switch measured with `switch_width`).
    pub fn hit(&self, x: i32, y: i32, switch_width: i32) -> Option<Hot> {
        let l = &self.layout;
        if !l.rect.contains(x, y) {
            return None;
        }
        if l.search.contains(x, y) {
            return Some(Hot::Search);
        }
        if self.switch_label().is_some() && l.switch(switch_width).contains(x, y) {
            return Some(Hot::Switch);
        }
        for (hot, rect) in [(Hot::User, l.user), (Hot::Documents, l.documents), (Hot::Power, l.power)] {
            if rect.contains(x, y) {
                return Some(hot);
            }
        }
        match self.view {
            View::Pinned => (0..self.tiles.len()).find(|&i| self.tile_rect(i).is_some_and(|r| r.contains(x, y))).map(Hot::Tile),
            _ => (self.scroll..self.list_len()).find(|&n| self.row_rect(n).is_some_and(|r| r.contains(x, y))).filter(|&n| self.selectable(n)).map(Hot::Row),
        }
    }

    /// The program highlighted, in the grid or the list.
    pub fn entry(&self, hot: Hot) -> Option<&Entry> {
        match (self.view, hot) {
            (View::Pinned, Hot::Tile(i)) => self.tiles.get(i),
            (View::All, Hot::Row(n)) => match self.all.get(n) {
                Some(Row::Entry(entry)) => Some(entry),
                _ => None,
            },
            _ => None,
        }
    }

    /// The command of a search's row.
    pub fn result_command(&self, n: usize) -> Option<Command> {
        let item = self.results.get(n).filter(|i| i.enabled)?;
        match &item.kind {
            Kind::Command(command) => Some(command.clone()),
            _ => None,
        }
    }

    /// The label of what is highlighted (tests, screen readers).
    pub fn hot_label(&self) -> Option<String> {
        match (self.view, self.hot) {
            (View::Search, Hot::Row(n)) => self.results.get(n).map(|i| i.label.replace('&', "")),
            (_, hot) => self.entry(hot).map(|e| e.name.clone()),
        }
    }

    /// The names the view lists (tests).
    pub fn labels(&self) -> Vec<String> {
        match self.view {
            View::Pinned => self.tiles.iter().map(|e| e.name.clone()).collect(),
            View::All => self.all.iter().filter_map(|r| match r { Row::Entry(e) => Some(e.name.clone()), Row::Letter(_) => None }).collect(),
            View::Search => self.results.iter().map(|i| i.label.replace('&', "")).collect(),
        }
    }
}
