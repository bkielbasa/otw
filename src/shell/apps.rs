//! The Apps page of the Settings window, in three tabs.
//!
//! Installed apps: the programs installers registered for uninstalling
//! (`...\CurrentVersion\Uninstall`, the machine's and its 32-bit view under
//! WOW6432Node, and the user's), with their publisher, version, size,
//! install date and icon; searched and sorted. Uninstall runs the
//! program's `UninstallString`, or its `QuietUninstallString` when the user
//! wants no questions; a program installed for everyone uninstalls with an
//! administrator's rights (User Account Control first). Windows Installer
//! products uninstall the same way, through their `MsiExec.exe /X{...}`.
//!
//! Default apps: the web browser links open with (the browsers registered
//! for `http`, `win32::userchoice::browsers`), and for each kind of file
//! some program opens, which one the user wants (`win32::assoc`: their
//! UserChoice). The kinds of picture are always there, with the shell's
//! picture viewer among their choices (#1031).
//!
//! Startup apps: what starts when the user logs on (`super::startup`: the
//! Run keys, the Startup folders), each with a switch kept where Windows
//! keeps it (StartupApproved). Everyone's take an administrator to switch.
//!
//! The page changes nothing itself: it gives [`Outcome`]s for the shell.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use super::fold;
use super::form::{self, BUTTON_H, FIELD_H};
use super::icons::{self, Bitmap, Art};
use super::{about::size_text, fit, Edit, Key, Mods};
use crate::win32::assoc::{self, Handler};
use crate::win32::gfx::Rect;
use crate::win32::collate;
use crate::win32::registry;
use crate::win32::theme;
use crate::win32::user::Painter;

const ROW: i32 = 40;
const EXT_ROW: i32 = 24;

use installed_programs::{Hive, Program, Registry, Value};

/// A program as its uninstall key tells of it (read by
/// [`installed_programs`], which the App Center's Installed page reads
/// the registry with too), and what the page shows of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    /// Its key, in full.
    pub key: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
    /// Bytes (EstimatedSize, or the folder's when the shell measured it).
    pub size: Option<u64>,
    /// `YYYY-MM-DD`.
    pub date: Option<String>,
    /// DisplayIcon: a file and an icon index.
    pub icon: Option<(String, i32)>,
    pub location: Option<String>,
    /// Installed for every user (HKEY_LOCAL_MACHINE).
    pub machine: bool,
    /// A Windows Installer product.
    pub msi: bool,
    /// Everything its key says, and how it uninstalls.
    pub program: Program,
}

impl App {
    fn new(program: Program, hkcu: &str) -> App {
        let root = match program.view.hive {
            Hive::LocalMachine => "HKEY_LOCAL_MACHINE",
            Hive::CurrentUser => hkcu,
        };
        App {
            key: format!("{root}\\{}", program.path()),
            name: program.name.clone(),
            publisher: program.publisher.clone(),
            version: program.version.clone(),
            size: program.size_kb.map(|kb| kb as u64 * 1024),
            date: program.install_date.clone(),
            icon: program.icon.clone(),
            location: program.location.clone(),
            machine: program.machine(),
            msi: program.msi,
            program,
        }
    }

    /// It registered how to uninstall it.
    pub fn can_uninstall(&self) -> bool {
        self.program.can_uninstall()
    }

    /// It can uninstall without questions.
    pub fn has_quiet(&self) -> bool {
        self.program.has_quiet()
    }
}

/// `20261130` as `2026-11-30` (other spellings as they are).
pub fn install_date(text: &str) -> String {
    installed_programs::install_date(text)
}

/// OTW's registry, for [`installed_programs`]; `hkcu` is the user's
/// `HKEY_CURRENT_USER`.
pub struct ShellRegistry<'a> {
    pub hkcu: &'a str,
}

impl ShellRegistry<'_> {
    fn full(&self, hive: Hive, path: &str) -> String {
        match hive {
            Hive::LocalMachine => format!("HKEY_LOCAL_MACHINE\\{path}"),
            Hive::CurrentUser => format!("{}\\{path}", self.hkcu),
        }
    }
}

impl Registry for ShellRegistry<'_> {
    fn subkeys(&self, hive: Hive, path: &str) -> Vec<String> {
        registry::subkeys(&self.full(hive, path))
    }

    fn values(&self, hive: Hive, path: &str) -> Vec<(String, Value)> {
        registry::values(&self.full(hive, path))
            .into_iter()
            .filter_map(|(name, kind, data)| {
                let value = match (kind, data.get(..4)) {
                    (1 | 2, _) => Value::Text(String::from_utf8_lossy(&data).trim_end_matches('\0').to_string()),
                    (4, Some(b)) => Value::Dword(u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
                    _ => return None,
                };
                Some((name, value))
            })
            .collect()
    }
}

/// The programs installed, for everyone (both views of the machine's) and
/// for the user (`hkcu`).
pub fn installed(hkcu: &str) -> Vec<App> {
    installed_programs::list(&ShellRegistry { hkcu }).into_iter().map(|p| App::new(p, hkcu)).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Installed,
    Defaults,
    Startup,
}

pub const TABS: [Tab; 3] = [Tab::Installed, Tab::Defaults, Tab::Startup];

impl Tab {
    pub fn label(self) -> &'static str {
        match self {
            Self::Installed => "Installed apps",
            Self::Defaults => "Default apps",
            Self::Startup => "Startup apps",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Name,
    Size,
    Date,
}

pub const SORTS: [(Sort, &str); 3] = [(Sort::Name, "Name"), (Sort::Size, "Size"), (Sort::Date, "Install date")];

/// The first row of Default apps: the web browser (its choices are the
/// browsers, each `Handler`'s class its registered application's name).
pub const WEB_BROWSER: &str = "Web browser";

/// A kind of file and the programs that open it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kind {
    pub ext: String,
    /// The one that opens it now.
    pub current: Option<Handler>,
    pub choices: Vec<Handler>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Nothing,
    Redraw,
    /// Run this program's uninstaller (quietly).
    Uninstall(App, bool),
    /// Open this kind of file with this program from now on.
    Choose(String, Handler),
    /// Start this program (its `startup::Entry::id`) at logon, or not.
    Startup(String, bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Tab(Tab),
    Search,
    Sort(Sort),
    Row(usize),
    Uninstall,
    Quiet,
    Kind(usize),
    Choice(usize),
    /// A startup program's row, its switch.
    Starter(usize),
    StarterSwitch(usize),
}

pub struct Page {
    pub rect: Rect,
    pub tab: Tab,
    pub apps: Vec<App>,
    /// Each program's icon (by key), as the shell found it.
    pub icons: Vec<(String, Bitmap)>,
    pub search: Edit,
    pub search_focus: bool,
    pub sort: Sort,
    /// The program chosen (its key).
    pub selected: Option<String>,
    pub scroll: usize,
    pub quiet: bool,
    pub kinds: Vec<Kind>,
    pub kind: Option<usize>,
    pub kind_scroll: usize,
    pub message: Option<(String, bool)>,
    /// When it was last read from the registry.
    pub read_at: Option<std::time::Instant>,
    /// What starts at logon, and whether it is switched on.
    pub startup: Vec<(super::startup::Entry, bool)>,
    pub starter: Option<usize>,
    pub starter_scroll: usize,
}

impl Page {
    pub fn new(rect: Rect) -> Self {
        Self {
            rect,
            tab: Tab::Installed,
            apps: Vec::new(),
            icons: Vec::new(),
            search: Edit::default(),
            search_focus: false,
            sort: Sort::Name,
            selected: None,
            scroll: 0,
            quiet: false,
            kinds: Vec::new(),
            kind: None,
            kind_scroll: 0,
            message: None,
            read_at: None,
            startup: Vec::new(),
            starter: None,
            starter_scroll: 0,
        }
    }

    /// The programs shown: those the search finds (in their name or
    /// publisher, without case or accents: `fold`), in the order chosen.
    pub fn shown(&self) -> Vec<&App> {
        let query = self.search.text.trim();
        let mut list: Vec<&App> = self
            .apps
            .iter()
            .filter(|a| query.is_empty() || fold::contains(&a.name, query).is_some() || fold::contains(&a.publisher, query).is_some())
            .collect();
        match self.sort {
            Sort::Name => list.sort_by(|a, b| collate::compare(&a.name, &b.name)),
            // Biggest and newest first; unknown last.
            Sort::Size => list.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| collate::compare(&a.name, &b.name))),
            Sort::Date => list.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| collate::compare(&a.name, &b.name))),
        }
        list
    }

    pub fn selected_app(&self) -> Option<&App> {
        let key = self.selected.as_ref()?;
        self.apps.iter().find(|a| &a.key == key)
    }

    // ── Layout ───────────────────────────────────────────────────────────

    fn left(&self) -> i32 {
        self.rect.left + 18
    }

    fn top(&self) -> i32 {
        self.rect.top + 14
    }

    pub fn tab_rect(&self, tab: Tab) -> Rect {
        let i = TABS.iter().position(|&t| t == tab).unwrap_or(0) as i32;
        Rect::sized(self.left() + i * 126, self.top() + 44, 120, BUTTON_H)
    }

    pub fn search_rect(&self) -> Rect {
        Rect::sized(self.left(), self.top() + 80, 220, FIELD_H)
    }

    pub fn sort_rect(&self, sort: Sort) -> Rect {
        let i = SORTS.iter().position(|s| s.0 == sort).unwrap_or(0) as i32;
        let right = self.rect.right - 18;
        Rect::sized(right - (3 - i) * 96, self.top() + 80, 90, BUTTON_H)
    }

    pub fn list_rect(&self) -> Rect {
        Rect::new(self.left(), self.top() + 112, self.rect.right - 18, self.rect.bottom - 18 - BUTTON_H - 12)
    }

    pub fn visible_rows(&self) -> usize {
        (self.list_rect().height() / ROW).max(1) as usize
    }

    pub fn row_rect(&self, index: usize) -> Option<Rect> {
        if index < self.scroll || index >= self.scroll + self.visible_rows() {
            return None;
        }
        let list = self.list_rect();
        let top = list.top + (index - self.scroll) as i32 * ROW;
        Some(Rect::new(list.left, top, list.right, top + ROW))
    }

    pub fn uninstall_rect(&self) -> Rect {
        Rect::sized(self.rect.right - 18 - 110, self.rect.bottom - 18 - BUTTON_H, 110, BUTTON_H)
    }

    pub fn quiet_rect(&self) -> Rect {
        let u = self.uninstall_rect();
        let r = form::switch_rect(0, 0, "Without questions");
        Rect::sized(u.left - 16 - r.width(), u.top + (BUTTON_H - form::SWITCH_H) / 2, r.width(), form::SWITCH_H)
    }

    /// The kinds of file (Default apps).
    pub fn kinds_rect(&self) -> Rect {
        Rect::new(self.left(), self.top() + 80, self.left() + 260, self.rect.bottom - 18)
    }

    pub fn kind_rect(&self, index: usize) -> Option<Rect> {
        let list = self.kinds_rect();
        let rows = (list.height() / EXT_ROW).max(1) as usize;
        if index < self.kind_scroll || index >= self.kind_scroll + rows {
            return None;
        }
        let top = list.top + (index - self.kind_scroll) as i32 * EXT_ROW;
        Some(Rect::new(list.left, top, list.right, top + EXT_ROW))
    }

    pub fn choice_rect(&self, index: usize) -> Rect {
        let left = self.kinds_rect().right + 20;
        Rect::sized(left, self.top() + 104 + index as i32 * (BUTTON_H + 6), (self.rect.right - 18 - left).min(320), BUTTON_H)
    }

    /// Startup apps' list.
    pub fn starters_rect(&self) -> Rect {
        Rect::new(self.left(), self.top() + 80, self.rect.right - 18, self.rect.bottom - 18 - BUTTON_H - 12)
    }

    pub fn starter_rect(&self, index: usize) -> Option<Rect> {
        let list = self.starters_rect();
        let rows = (list.height() / ROW).max(1) as usize;
        if index < self.starter_scroll || index >= self.starter_scroll + rows {
            return None;
        }
        let top = list.top + (index - self.starter_scroll) as i32 * ROW;
        Some(Rect::new(list.left, top, list.right, top + ROW))
    }

    /// The switch of a startup program's row.
    pub fn starter_switch_rect(&self, index: usize) -> Option<Rect> {
        let row = self.starter_rect(index)?;
        Some(Rect::sized(row.right - 12 - form::SWITCH_W - 34, row.top + (ROW - form::SWITCH_H) / 2, form::SWITCH_W + 34, form::SWITCH_H))
    }

    fn switch_starter(&self, index: usize) -> Outcome {
        match self.startup.get(index) {
            Some((entry, on)) => Outcome::Startup(entry.id(), !on),
            None => Outcome::Nothing,
        }
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        if let Some(&tab) = TABS.iter().find(|&&t| self.tab_rect(t).contains(x, y)) {
            return Some(Hit::Tab(tab));
        }
        match self.tab {
            Tab::Installed => {
                if self.search_rect().contains(x, y) {
                    return Some(Hit::Search);
                }
                if let Some(&(sort, _)) = SORTS.iter().find(|s| self.sort_rect(s.0).contains(x, y)) {
                    return Some(Hit::Sort(sort));
                }
                if self.uninstall_rect().contains(x, y) {
                    return Some(Hit::Uninstall);
                }
                if self.quiet_rect().contains(x, y) {
                    return Some(Hit::Quiet);
                }
                let count = self.shown().len();
                (self.scroll..count).find(|&i| self.row_rect(i).is_some_and(|r| r.contains(x, y))).map(Hit::Row)
            }
            Tab::Defaults => {
                if let Some(i) = (self.kind_scroll..self.kinds.len()).find(|&i| self.kind_rect(i).is_some_and(|r| r.contains(x, y))) {
                    return Some(Hit::Kind(i));
                }
                let choices = self.kind.and_then(|k| self.kinds.get(k)).map_or(0, |k| k.choices.len());
                (0..choices).find(|&i| self.choice_rect(i).contains(x, y)).map(Hit::Choice)
            }
            Tab::Startup => {
                let i = (self.starter_scroll..self.startup.len()).find(|&i| self.starter_rect(i).is_some_and(|r| r.contains(x, y)))?;
                Some(if self.starter_switch_rect(i).is_some_and(|r| r.contains(x, y)) { Hit::StarterSwitch(i) } else { Hit::Starter(i) })
            }
        }
    }

    // ── Behaviour ────────────────────────────────────────────────────────

    fn uninstall(&self) -> Outcome {
        match self.selected_app() {
            Some(app) if app.can_uninstall() => Outcome::Uninstall(app.clone(), self.quiet && app.has_quiet()),
            _ => Outcome::Nothing,
        }
    }

    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        let hit = self.hit(x, y);
        self.search_focus = hit == Some(Hit::Search);
        match hit {
            None => Outcome::Redraw,
            Some(Hit::Tab(tab)) => {
                self.tab = tab;
                self.message = None;
                Outcome::Redraw
            }
            Some(Hit::Search) => Outcome::Redraw,
            Some(Hit::Sort(sort)) => {
                self.sort = sort;
                Outcome::Redraw
            }
            Some(Hit::Row(index)) => {
                self.selected = self.shown().get(index).map(|a| a.key.clone());
                Outcome::Redraw
            }
            Some(Hit::Quiet) => {
                if self.selected_app().is_some_and(|a| a.has_quiet()) {
                    self.quiet = !self.quiet;
                }
                Outcome::Redraw
            }
            Some(Hit::Uninstall) => self.uninstall(),
            Some(Hit::Kind(index)) => {
                self.kind = Some(index);
                Outcome::Redraw
            }
            Some(Hit::Choice(index)) => {
                let Some(kind) = self.kind.and_then(|k| self.kinds.get(k)) else { return Outcome::Nothing };
                match kind.choices.get(index) {
                    Some(handler) => Outcome::Choose(kind.ext.clone(), handler.clone()),
                    None => Outcome::Nothing,
                }
            }
            Some(Hit::Starter(index)) => {
                self.starter = Some(index);
                Outcome::Redraw
            }
            Some(Hit::StarterSwitch(index)) => {
                self.starter = Some(index);
                self.switch_starter(index)
            }
        }
    }

    /// The text box that has the keyboard, and where it is: the search.
    pub fn text_box(&self) -> Option<(&Edit, Rect)> {
        (self.tab == Tab::Installed && self.search_focus).then(|| (&self.search, self.search_rect()))
    }

    pub fn text_box_mut(&mut self) -> Option<&mut Edit> {
        (self.tab == Tab::Installed && self.search_focus).then_some(&mut self.search)
    }

    pub fn key(&mut self, key: Key, mods: Mods) -> Outcome {
        if self.tab == Tab::Installed && self.search_focus {
            if key == Key::Escape {
                self.search_focus = false;
                return Outcome::Redraw;
            }
            if self.search.key(key, mods) {
                self.scroll = 0;
                return Outcome::Redraw;
            }
        }
        match self.tab {
            Tab::Installed => {
                let keys: Vec<String> = self.shown().iter().map(|a| a.key.clone()).collect();
                if keys.is_empty() {
                    return Outcome::Nothing;
                }
                let at = self.selected.as_ref().and_then(|k| keys.iter().position(|x| x == k));
                let to = match key {
                    Key::Down => at.map_or(0, |i| (i + 1).min(keys.len() - 1)),
                    Key::Up => at.map_or(0, |i| i.saturating_sub(1)),
                    Key::Home => 0,
                    Key::End => keys.len() - 1,
                    Key::Delete => return self.uninstall(),
                    _ => return Outcome::Nothing,
                };
                self.selected = Some(keys[to].clone());
                let page = self.visible_rows();
                if to < self.scroll {
                    self.scroll = to;
                } else if to >= self.scroll + page {
                    self.scroll = to + 1 - page;
                }
                Outcome::Redraw
            }
            Tab::Defaults => {
                if self.kinds.is_empty() {
                    return Outcome::Nothing;
                }
                let last = self.kinds.len() - 1;
                self.kind = Some(match (key, self.kind) {
                    (Key::Down, Some(i)) => (i + 1).min(last),
                    (Key::Up, Some(i)) => i.saturating_sub(1),
                    (Key::Down | Key::Up, None) => 0,
                    _ => return Outcome::Nothing,
                });
                Outcome::Redraw
            }
            Tab::Startup => {
                if self.startup.is_empty() {
                    return Outcome::Nothing;
                }
                let last = self.startup.len() - 1;
                let to = match (key, self.starter) {
                    (Key::Char(' ') | Key::Enter, Some(i)) => return self.switch_starter(i),
                    (Key::Down, Some(i)) => (i + 1).min(last),
                    (Key::Up, Some(i)) => i.saturating_sub(1),
                    (Key::Down | Key::Up, None) => 0,
                    _ => return Outcome::Nothing,
                };
                self.starter = Some(to);
                let rows = (self.starters_rect().height() / ROW).max(1) as usize;
                if to < self.starter_scroll {
                    self.starter_scroll = to;
                } else if to >= self.starter_scroll + rows {
                    self.starter_scroll = to + 1 - rows;
                }
                Outcome::Redraw
            }
        }
    }

    pub fn wheel(&mut self, lines: i32) {
        match self.tab {
            Tab::Installed => {
                let max = self.shown().len().saturating_sub(self.visible_rows());
                self.scroll = (self.scroll as i32 - lines).clamp(0, max as i32) as usize;
            }
            Tab::Defaults => {
                let rows = (self.kinds_rect().height() / EXT_ROW).max(1) as usize;
                let max = self.kinds.len().saturating_sub(rows);
                self.kind_scroll = (self.kind_scroll as i32 - lines * 3).clamp(0, max as i32) as usize;
            }
            Tab::Startup => {
                let rows = (self.starters_rect().height() / ROW).max(1) as usize;
                let max = self.startup.len().saturating_sub(rows);
                self.starter_scroll = (self.starter_scroll as i32 - lines).clamp(0, max as i32) as usize;
            }
        }
    }

    /// Show the Default apps tab on kind `ext`.
    pub fn show_kind(&mut self, ext: &str) {
        self.tab = Tab::Defaults;
        self.kind = self.kinds.iter().position(|k| k.ext.eq_ignore_ascii_case(ext));
        if let Some(i) = self.kind {
            self.kind_scroll = self.kind_scroll.min(i);
        }
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub fn paint(&self, p: &mut Painter<'_>) {
        let r = self.rect;
        p.fill(r, theme::surface());
        let (left, top) = (self.left(), self.top());
        let width = r.right - 18 - left;
        p.utext(left, top, "Apps", theme::text(), true);
        p.utext(left, top + 18, &fit("Uninstall programs, choose which program opens each kind of file, and what starts when you log on.", width), theme::text_dim(), false);
        for tab in TABS {
            form::choice(p, self.tab_rect(tab), tab.label(), self.tab == tab, true);
        }
        match self.tab {
            Tab::Installed => self.paint_installed(p),
            Tab::Defaults => self.paint_defaults(p),
            Tab::Startup => self.paint_startup(p),
        }
    }

    fn paint_startup(&self, p: &mut Painter<'_>) {
        let list = self.starters_rect();
        theme::rounded_box(p, list, 3, theme::well(), theme::border());
        if self.startup.is_empty() {
            p.utext(list.left + 12, list.top + 12, "Nothing starts when you log on.", theme::text_dim(), false);
        }
        for (index, (entry, on)) in self.startup.iter().enumerate() {
            let Some(row) = self.starter_rect(index) else { continue };
            if self.starter == Some(index) {
                p.fill(Rect::new(row.left + 1, row.top + 1, row.right - 1, row.bottom - 1), theme::selection());
            }
            let switch = self.starter_switch_rect(index).unwrap_or(row);
            let width = switch.left - row.left - 24;
            p.utext(row.left + 12, row.top + 5, &fit(&entry.display_name(), width), theme::text(), true);
            let detail = format!("{}  ·  {}", entry.source.place(), entry.command);
            p.utext(row.left + 12, row.top + 21, &fit(&detail, width), theme::text_dim(), false);
            form::switch(p, switch, *on, true, if *on { "On" } else { "Off" });
        }
        let note = match (&self.message, self.starter.and_then(|i| self.startup.get(i))) {
            (Some((message, failed)), _) => Some((message.clone(), *failed)),
            (None, Some((e, _))) if e.source.machine() => Some(("Started for everyone: switching it needs an administrator.".to_string(), false)),
            _ => None,
        };
        if let Some((message, failed)) = note {
            form::note(p, self.left(), self.rect.bottom - 18 - BUTTON_H + 5, self.rect.right - 18 - self.left(), &message, failed);
        }
    }

    fn paint_installed(&self, p: &mut Painter<'_>) {
        let search = self.search_rect();
        form::field(p, search, &self.search, self.search_focus, true);
        if self.search.text.is_empty() && !self.search_focus {
            p.utext(search.left + 6, search.top + 5, "Search apps", theme::text_disabled(), false);
        }
        for (sort, label) in SORTS {
            form::choice(p, self.sort_rect(sort), label, self.sort == sort, true);
        }
        let list = self.list_rect();
        theme::rounded_box(p, list, 3, theme::well(), theme::border());
        let shown = self.shown();
        if shown.is_empty() {
            let text = if self.apps.is_empty() { "No programs are installed." } else { "No programs match the search." };
            p.utext(list.left + 12, list.top + 12, text, theme::text_dim(), false);
        }
        for (index, app) in shown.iter().enumerate() {
            let Some(row) = self.row_rect(index) else { continue };
            if self.selected.as_ref() == Some(&app.key) {
                p.fill(Rect::new(row.left + 1, row.top + 1, row.right - 1, row.bottom - 1), theme::selection());
            }
            let icon = self.icons.iter().find(|(k, _)| *k == app.key).map_or(icons::Picture::Art(Art::Program), |(_, b)| icons::Picture::Bitmap(b.clone()));
            icon.draw(p, row.left + 8, row.top + (ROW - 16) / 2, 16);
            let right_column = 170;
            let text_width = row.width() - 40 - right_column;
            p.utext(row.left + 34, row.top + 5, &fit(&app.name, text_width), theme::text(), true);
            let mut detail: Vec<&str> = Vec::new();
            if !app.publisher.is_empty() {
                detail.push(&app.publisher);
            }
            if !app.version.is_empty() {
                detail.push(&app.version);
            }
            let whom = if app.machine { "everyone" } else { "you" };
            let detail = format!("{}{}installed for {whom}", detail.join("  ·  "), if detail.is_empty() { "" } else { "  ·  " });
            p.utext(row.left + 34, row.top + 21, &fit(&detail, text_width), theme::text_dim(), false);
            let size = app.size.map(size_text).unwrap_or_default();
            let size_bytes = String::from(&size);
            p.utext(row.right - 12 - glyphs::width(&size_bytes), row.top + 5, &size_bytes, theme::text(), false);
            if let Some(date) = &app.date {
                let date = String::from(date);
                p.utext(row.right - 12 - glyphs::width(&date), row.top + 21, &date, theme::text_dim(), false);
            }
        }
        let app = self.selected_app();
        let quiet_possible = app.is_some_and(|a| a.has_quiet());
        let q = self.quiet_rect();
        form::switch(p, q, self.quiet && quiet_possible, quiet_possible, "Without questions");
        let can = app.is_some_and(|a| a.can_uninstall());
        form::button(p, self.uninstall_rect(), "Uninstall", true, can);
        let note = match (&self.message, app) {
            (Some((message, failed)), _) => Some((message.clone(), *failed)),
            (None, Some(a)) if a.machine => Some(("Installed for everyone: uninstalling it needs an administrator.".to_string(), false)),
            _ => None,
        };
        if let Some((message, failed)) = note {
            form::note(p, self.left(), self.uninstall_rect().top + 5, q.left - 12 - self.left(), &message, failed);
        }
    }

    fn paint_defaults(&self, p: &mut Painter<'_>) {
        let list = self.kinds_rect();
        theme::rounded_box(p, list, 3, theme::well(), theme::border());
        for (index, kind) in self.kinds.iter().enumerate() {
            let Some(row) = self.kind_rect(index) else { continue };
            if self.kind == Some(index) {
                p.fill(Rect::new(row.left + 1, row.top, row.right - 1, row.bottom), theme::selection());
            }
            let label = String::from(&kind.ext);
            p.utext(row.left + 8, row.top + 5, &label, theme::text(), true);
            let name = kind.current.as_ref().map_or("(none)", |h| h.name.as_str());
            let at = 70.max(glyphs::width(&label) + 18);
            p.utext(row.left + at, row.top + 5, &fit(name, row.width() - at - 8), theme::text_dim(), false);
        }
        let left = list.right + 20;
        let Some(kind) = self.kind.and_then(|k| self.kinds.get(k)) else {
            p.utext(left, self.top() + 84, "Choose a kind of file.", theme::text_dim(), false);
            return;
        };
        let title = if kind.ext == WEB_BROWSER { "Open web links with".to_string() } else { format!("Open {} files with", kind.ext) };
        p.utext(left, self.top() + 84, &fit(&title, self.rect.right - 18 - left), theme::text(), false);
        if kind.choices.is_empty() && kind.ext == WEB_BROWSER {
            p.utext(left, self.top() + 108, &fit("No web browser is installed.", self.rect.right - 18 - left), theme::text_dim(), false);
        }
        for (index, handler) in kind.choices.iter().enumerate() {
            let chosen = kind.current.as_ref().is_some_and(|c| c.program().eq_ignore_ascii_case(&handler.program()));
            form::choice(p, self.choice_rect(index), &handler.name, chosen, true);
        }
        if let Some((message, failed)) = &self.message {
            let below = self.choice_rect(kind.choices.len());
            form::note(p, left, below.top + 6, self.rect.right - 18 - left, message, *failed);
        }
    }
}

/// Default apps' row of files of `ext`: the program that opens them
/// (`current`, if there) and the programs that could (`choices`); for a
/// kind of picture, the shell's picture viewer among the choices, last,
/// and the one that opens them when the user chose it or no program does.
pub fn picture_viewer_offered(ext: &str, hkcu: &str, current: Option<Handler>, mut choices: Vec<Handler>) -> Kind {
    if !assoc::is_picture(ext) {
        return Kind { ext: ext.to_string(), current, choices };
    }
    let viewer = assoc::picture_viewer();
    let current = if assoc::viewer_chosen(ext, hkcu) { Some(viewer.clone()) } else { current.or_else(|| Some(viewer.clone())) };
    choices.push(viewer);
    Kind { ext: ext.to_string(), current, choices }
}

// ── The shell's side ─────────────────────────────────────────────────────

use super::launch::LaunchRequest;
use super::popup::{Command, Item};
use super::volume::{parse_path, path_text, VolPath};
use super::{settings::Section, Pending, Shell};

impl Shell {
    /// The user's `HKEY_CURRENT_USER`, as a key path.
    pub(super) fn user_hkcu(&self) -> String {
        self.user.clone().unwrap_or_else(crate::win32::security::Token::legacy).hkcu().join("\\")
    }

    /// The Apps page, read again from the registry.
    pub(super) fn show_apps(&mut self) {
        let hkcu = self.user_hkcu();
        let mut apps = installed(&hkcu);
        for app in &mut apps {
            if app.size.is_none() {
                app.size = app.location.as_ref().and_then(|l| self.folder_size(l));
            }
        }
        let icons: Vec<(String, Bitmap)> = apps
            .iter()
            .filter_map(|a| {
                let (file, _) = a.icon.clone()?;
                let path = parse_path(&file);
                self.volume.as_ref().filter(|v| v.exists(&path))?;
                Some((a.key.clone(), self.icon_for(&path, false, 16, 0).0.bitmap()?.clone()))
            })
            .collect();
        // (Programs uninstalled since are left out.)
        let there = |h: &Handler| self.program_on_drive(&h.program()).is_some();
        let mut kinds: Vec<Kind> = vec![self.web_browser_kind(&hkcu)];
        // The kinds of picture are there whatever opens them: the shell's
        // picture viewer does (#1031).
        let mut extensions = assoc::extensions(&hkcu);
        for ext in assoc::PICTURE_EXTENSIONS {
            if !extensions.iter().any(|e| e == ext) {
                extensions.push(ext.to_string());
            }
        }
        extensions.sort();
        kinds.extend(extensions.into_iter().map(|ext| picture_viewer_offered(&ext, &hkcu, assoc::default_handler(&ext, &hkcu).filter(there), assoc::candidates(&ext, &hkcu).into_iter().filter(there).collect())));
        let startup = self.startup_listed();
        let generation = registry::generation();
        let window = self.settings.as_mut().expect("open");
        let content = window.content_rect();
        let page = window.apps.get_or_insert_with(|| Page::new(content));
        if let Some(gone) = page.selected_app().filter(|a| !apps.iter().any(|b| b.key == a.key)).map(|a| a.name.clone()) {
            page.selected = None;
            page.message = Some((format!("{gone} was uninstalled."), false));
        }
        page.apps = apps;
        page.read_at = Some(crate::shell::now());
        page.icons = icons;
        page.kinds = kinds;
        page.startup = startup;
        page.starter = page.starter.filter(|&i| i < page.startup.len());
        self.apps_generation = generation;
    }

    /// Default apps' web browser: the browsers installed, the one links
    /// open with (else, whatever opens them).
    fn web_browser_kind(&self, hkcu: &str) -> Kind {
        let handler = |b: crate::win32::userchoice::Browser| Handler { prog_id: b.app, name: b.name, command: b.command };
        let there = |h: &Handler| self.program_on_drive(&h.program()).is_some();
        let current = crate::win32::userchoice::default_browser(hkcu).map(handler).or_else(|| {
            let (program, _) = assoc::open_command("http://", "open", "", hkcu)?;
            let file = program.rsplit('\\').next().unwrap_or(&program).to_string();
            Some(Handler { prog_id: String::new(), name: assoc::friendly(&file), command: format!("\"{program}\" %1") })
        });
        let choices = crate::win32::userchoice::browsers(hkcu).into_iter().map(handler).filter(there).collect();
        Kind { ext: WEB_BROWSER.to_string(), current: current.filter(there), choices }
    }

    /// The size of a folder on drive C: (`C:\...`), its files all the way
    /// down (None when it is not there).
    fn folder_size(&self, folder: &str) -> Option<u64> {
        let volume = self.volume.as_ref()?;
        let root = parse_path(folder);
        if root.is_empty() || !volume.is_dir(&root) {
            return None;
        }
        let mut total = 0u64;
        let mut pending = vec![root];
        let mut seen = 0;
        while let Some(dir) = pending.pop() {
            for entry in volume.list(&dir).unwrap_or_default() {
                seen += 1;
                if seen > 20_000 {
                    return Some(total);
                }
                let path = super::join(&dir, &entry.name);
                if entry.is_dir {
                    pending.push(path);
                } else {
                    total += entry.size;
                }
            }
        }
        Some(total)
    }

    pub(super) fn apps_page(&mut self) -> Option<&mut Page> {
        self.settings.as_mut()?.apps.as_mut()
    }

    fn apps_said(&mut self, message: String, failed: bool) {
        if let Some(page) = self.apps_page() {
            page.message = Some((message, failed));
        }
    }

    /// What the Apps page asked for.
    pub(super) fn apps_outcome(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Nothing | Outcome::Redraw => {}
            Outcome::Uninstall(app, quiet) => self.uninstall_app(&app, quiet),
            Outcome::Choose(ext, handler) if ext == WEB_BROWSER => {
                let hkcu = self.user_hkcu();
                let Some(browser) = crate::win32::userchoice::browsers(&hkcu).into_iter().find(|b| b.app == handler.prog_id) else { return };
                crate::win32::userchoice::choose_browser(&hkcu, &browser);
                self.show_apps();
                self.apps_said(format!("Web links open with {} from now on.", browser.name), false);
            }
            Outcome::Startup(id, on) => self.switch_startup(&id, on),
            Outcome::Choose(ext, handler) => {
                let hkcu = self.user_hkcu();
                assoc::choose(&ext, &handler, &hkcu);
                self.show_apps();
                self.apps_said(format!("{ext} files open with {} from now on.", handler.name), false);
            }
        }
    }

    /// Run `app`'s uninstaller, as its key says now (the command
    /// [`installed_programs`] gives, the App Center's too): for everyone's,
    /// with an administrator's rights (asked for first).
    fn uninstall_app(&mut self, app: &App, quiet: bool) {
        let hkcu = self.user_hkcu();
        let Some(program) = installed_programs::read(&ShellRegistry { hkcu: &hkcu }, app.program.view, &app.program.key) else {
            self.show_apps();
            return self.apps_said(format!("{} is no longer installed.", app.name), false);
        };
        let Some(command) = program.uninstall_command(quiet) else {
            return self.apps_said(format!("{} cannot be uninstalled from here.", app.name), true);
        };
        let Some(path) = self.program_on_drive(&command.program) else {
            return self.apps_said(format!("The uninstaller of {} is not there: {}", app.name, command.program), true);
        };
        let name = path.last().cloned().unwrap_or_default();
        let request = LaunchRequest { name: name.clone(), path: path_text(&path), arguments: command.args.clone(), token: None, start: Default::default() };
        let guest = self.volume.as_ref().map(|v| v.guest_path(&path)).unwrap_or(command.program.clone());
        self.apps_said(format!("Uninstalling {}...", app.name), false);
        if command.elevate {
            self.elevate_then(Pending::Launch(request), &format!("Uninstall {}", app.name), &guest);
        } else {
            self.launch = Some(request);
            self.focus = super::Focus::Program;
        }
    }

    /// A program named by a command (`C:\...`, or a bare name found in
    /// `C:\WINDOWS` and its SYSTEM folder, as MsiExec.exe is).
    pub(super) fn program_on_drive(&self, program: &str) -> Option<VolPath> {
        let volume = self.volume.as_ref()?;
        let path = parse_path(program);
        if program.contains('\\') {
            return volume.exists(&path).then(|| volume.canonical(&path));
        }
        ["\\WINDOWS\\SYSTEM", "\\WINDOWS", "\\WINDOWS\\SYSTEM32"]
            .iter()
            .map(|dir| super::join(&parse_path(dir), program))
            .find(|p| volume.exists(p))
            .map(|p| volume.canonical(&p))
    }

    /// Time passed: what installers and uninstallers changed shows.
    pub(super) fn tick_apps(&mut self) -> bool {
        if self.settings.as_ref().is_none_or(|w| w.section != Section::Apps) || registry::generation() == self.apps_generation {
            return false;
        }
        // (An installer changes it thousands of times: once a second.)
        let recent = self.settings.as_ref().and_then(|w| w.apps.as_ref()).and_then(|p| p.read_at).is_some_and(|at| crate::shell::now().saturating_duration_since(at) < std::time::Duration::from_secs(1));
        if recent {
            return false;
        }
        self.show_apps();
        true
    }

    // ── Opening files ────────────────────────────────────────────────────

    /// How the user's associations open the document at `path`: the
    /// program and its arguments.
    pub(super) fn association(&self, path: &[String]) -> Option<(VolPath, String)> {
        let volume = self.volume.as_ref()?;
        let guest = volume.guest_path(path);
        let (program, arguments) = assoc::open_command(&guest, "open", "", &self.user_hkcu())?;
        Some((self.program_on_drive(&program)?, arguments))
    }

    /// How the user's associations open URL `url` (`https://...`, by its
    /// scheme: the browser the user chose, else the protocol's own class):
    /// the program and its arguments.
    pub(super) fn url_handler(&self, url: &str) -> Option<(VolPath, String)> {
        assoc::url_scheme(url)?;
        let (program, arguments) = assoc::open_command(url, "open", "", &self.user_hkcu())?;
        Some((self.program_on_drive(&program)?, arguments))
    }

    /// The folder window's "Open with" for a document: the programs that
    /// open its kind, and the choice of the default.
    pub(super) fn open_with_menu(&self, path: &[String]) -> Option<Item> {
        let name = path.last()?;
        let ext = assoc::extension(name)?;
        let hkcu = self.user_hkcu();
        let mut items: Vec<Item> = assoc::candidates(&ext, &hkcu)
            .into_iter()
            .filter(|h| self.program_on_drive(&h.program()).is_some())
            .map(|h| {
                let program = parse_path(&h.program());
                let icon = self.icon_for(&program, false, 16, 0).0;
                Item::command(&h.name.replace('&', "&&"), Command::OpenWith(path.to_vec(), h.prog_id.clone())).icon(icon, false)
            })
            .collect();
        if !items.is_empty() {
            items.push(Item::separator());
        }
        items.push(Item::command("Choose the &default program...", Command::ChooseDefault(ext)));
        Some(Item::submenu("Open wit&h", items))
    }

    /// Open `path` with the program of class `prog_id` (Open with): it is
    /// remembered among the kind's programs.
    pub(super) fn open_with(&mut self, path: VolPath, prog_id: &str) {
        let Some(volume) = self.volume.clone() else { return };
        let hkcu = self.user_hkcu();
        let name = path.last().cloned().unwrap_or_default();
        let Some(ext) = assoc::extension(&name) else { return };
        let Some(handler) = assoc::candidates(&ext, &hkcu).into_iter().find(|h| h.prog_id.eq_ignore_ascii_case(prog_id)) else { return };
        // A program opened with by hand becomes one of the kind's.
        if assoc::command(&handler.prog_id, "open", &hkcu).is_none() {
            assoc::register_application(&handler.program(), &hkcu);
        }
        assoc::remember(&ext, &handler, &hkcu);
        let (program, template) = assoc::split_command(&handler.command);
        let arguments = assoc::arguments(&template, &volume.guest_path(&path), "");
        match self.program_on_drive(&program) {
            Some(program) => self.start_program(program, arguments),
            None => self.message(&name, &format!("Cannot find the program '{program}'.")),
        }
    }

    /// Settings' Default apps, on files of `ext`.
    pub(super) fn choose_default(&mut self, ext: &str) {
        self.open_settings(Section::Apps);
        if let Some(page) = self.apps_page() {
            page.show_kind(ext);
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

    fn drive(tag: &str) -> std::path::PathBuf {
        let root = crate::win32::crt::TestDir::drive(&format!("apps-{tag}")).kept();
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        root
    }

    const HKCU: &str = "HKEY_USERS\\S-1-5-21-1-2-3-1001";

    fn register(root: &str, key: &str, values: &[(&str, &str)]) {
        for (name, value) in values {
            registry::set_string(&format!("{root}\\{key}"), name, value.as_bytes());
        }
    }

    const UNINSTALL: &str = "Microsoft\\Windows\\CurrentVersion\\Uninstall";

    #[test]
    fn installed_programs_come_from_the_uninstall_keys_of_both_views_and_the_user() {
        let root = drive("installed");
        let machine = format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\{UNINSTALL}");
        register(&machine, "Notepad++", &[("DisplayName", "Notepad++ (64-bit x64)"), ("Publisher", "Notepad++ Team"), ("DisplayVersion", "8.9.9.1"), ("UninstallString", "\"C:\\Program Files\\Notepad++\\uninstall.exe\""), ("DisplayIcon", "C:\\Program Files\\Notepad++\\notepad++.exe,0"), ("InstallDate", "20261130")]);
        registry::set(&format!("{machine}\\Notepad++"), "EstimatedSize", 4, &12_000u32.to_le_bytes());
        // Not listed: a system component, an update, a key without a name.
        register(&machine, "Runtime", &[("DisplayName", "Runtime"), ("UninstallString", "x.exe")]);
        registry::set(&format!("{machine}\\Runtime"), "SystemComponent", 4, &1u32.to_le_bytes());
        register(&machine, "KB1", &[("DisplayName", "Update for Runtime"), ("ParentKeyName", "Runtime")]);
        register(&machine, "Nameless", &[("UninstallString", "y.exe")]);
        // The 32-bit view, and an MSI product.
        let wow = format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\{UNINSTALL}");
        register(&wow, "{11111111-2222-3333-4444-555555555555}", &[("DisplayName", "Old Tool"), ("UninstallString", "MsiExec.exe /X{11111111-2222-3333-4444-555555555555}")]);
        registry::set(&format!("{wow}\\{{11111111-2222-3333-4444-555555555555}}"), "WindowsInstaller", 4, &1u32.to_le_bytes());
        // The user's own.
        register(&format!("{HKCU}\\Software\\{UNINSTALL}"), "NotepadNext", &[("DisplayName", "NotepadNext"), ("UninstallString", "C:\\Users\\ann\\AppData\\Local\\NotepadNext\\Uninstall.exe"), ("QuietUninstallString", "C:\\Users\\ann\\AppData\\Local\\NotepadNext\\Uninstall.exe /S")]);
        let apps = installed(HKCU);
        let names: Vec<&str> = apps.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Notepad++ (64-bit x64)", "Old Tool", "NotepadNext"]);
        let npp = &apps[0];
        assert_eq!((npp.publisher.as_str(), npp.version.as_str(), npp.size, npp.date.as_deref()), ("Notepad++ Team", "8.9.9.1", Some(12_000 * 1024), Some("2026-11-30")));
        assert_eq!(npp.icon, Some(("C:\\Program Files\\Notepad++\\notepad++.exe".into(), 0)));
        assert!(npp.machine && !apps[2].machine && apps[1].msi);
        assert_eq!(apps[2].key, format!("{HKCU}\\Software\\{UNINSTALL}\\NotepadNext"));
        // The commands the App Center's Installed page runs too: Windows
        // Installer's /X, the user's own without an administrator.
        let msi = apps[1].program.uninstall_command(false).unwrap();
        assert_eq!((msi.line().as_str(), msi.elevate), ("msiexec.exe /x {11111111-2222-3333-4444-555555555555}", true));
        let next = apps[2].program.uninstall_command(true).unwrap();
        assert_eq!((next.args.as_str(), next.elevate, next.quiet), ("/S", false, true));
        let _ = std::fs::remove_dir_all(root);
    }

    fn app(name: &str, size: Option<u64>, date: Option<&str>) -> App {
        let program = Program { key: name.into(), name: name.into(), uninstall: Some(format!("{name}.exe")), ..Program::default() };
        App { key: format!("K\\{name}"), name: name.into(), publisher: "Pub".into(), size, date: date.map(str::to_string), program, ..App::default() }
    }

    fn center(r: Rect) -> (i32, i32) {
        (r.left + r.width() / 2, r.top + r.height() / 2)
    }

    #[test]
    fn the_list_is_searched_and_sorted() {
        let mut page = Page::new(Rect::sized(200, 50, 640, 500));
        page.apps = vec![app("beta", Some(10), Some("2026-01-02")), app("Alpha", None, Some("2026-05-01")), app("gamma", Some(99), None)];
        let names = |p: &Page| p.shown().iter().map(|a| a.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&page), ["Alpha", "beta", "gamma"]);
        page.click(center(page.sort_rect(Sort::Size)).0, center(page.sort_rect(Sort::Size)).1);
        assert_eq!(names(&page), ["gamma", "beta", "Alpha"]);
        page.sort = Sort::Date;
        assert_eq!(names(&page), ["Alpha", "beta", "gamma"]);
        // Typing in the search field narrows the list.
        let (x, y) = center(page.search_rect());
        page.click(x, y);
        page.key(Key::Char('M'), Mods::default());
        assert_eq!(names(&page), ["gamma"]);
    }

    #[test]
    fn names_sort_with_accents_beside_their_letters_and_numbers_by_value() {
        let mut page = Page::new(Rect::sized(200, 50, 640, 500));
        page.apps = ["Żółw Notatnik", "zebra", "ÉCOLE Suite", "Editor", "Tool 10", "Tool 2"].into_iter().map(|n| app(n, None, None)).collect();
        let names = page.shown().iter().map(|a| a.name.clone()).collect::<Vec<_>>();
        assert_eq!(names, ["ÉCOLE Suite", "Editor", "Tool 2", "Tool 10", "zebra", "Żółw Notatnik"]);
    }

    #[test]
    fn the_search_ignores_case_for_all_of_unicode_and_accents() {
        let mut page = Page::new(Rect::sized(200, 50, 640, 500));
        let mut zolw = app("Żółw Notatnik", None, None);
        zolw.publisher = "Łódź Software".into();
        page.apps = vec![zolw, app("ÉCOLE Suite", None, None), app("Straße Maps", None, None), app("Notepad", None, None)];
        let found = |page: &mut Page, query: &str| {
            page.search.text = query.into();
            page.shown().iter().map(|a| a.name.clone()).collect::<Vec<_>>()
        };
        assert_eq!(found(&mut page, "żółw"), ["Żółw Notatnik"]);
        assert_eq!(found(&mut page, "zolw"), ["Żółw Notatnik"]);
        assert_eq!(found(&mut page, "LODZ"), ["Żółw Notatnik"], "by its publisher");
        assert_eq!(found(&mut page, "école"), ["ÉCOLE Suite"]);
        assert_eq!(found(&mut page, "strasse"), ["Straße Maps"]);
        assert_eq!(found(&mut page, "notat"), ["Żółw Notatnik"]);
    }

    #[test]
    fn uninstall_runs_the_chosen_programs_uninstaller_quietly_when_asked() {
        let mut page = Page::new(Rect::sized(200, 50, 640, 500));
        let mut quiet = app("Quiet", None, None);
        quiet.program.quiet = Some("Quiet.exe /S".into());
        page.apps = vec![app("Plain", None, None), quiet.clone()];
        assert_eq!(page.click(center(page.uninstall_rect()).0, center(page.uninstall_rect()).1), Outcome::Nothing, "none chosen");
        let (x, y) = center(page.row_rect(1).unwrap());
        page.click(x, y);
        assert_eq!(page.selected.as_deref(), Some("K\\Quiet"));
        let (qx, qy) = center(page.quiet_rect());
        page.click(qx, qy);
        assert!(page.quiet);
        assert_eq!(page.key(Key::Delete, Mods::default()), Outcome::Uninstall(quiet, true));
        // A program without a quiet uninstaller is asked as it is.
        page.key(Key::Up, Mods::default());
        assert!(matches!(page.key(Key::Delete, Mods::default()), Outcome::Uninstall(a, false) if a.name == "Plain"));
    }

    #[test]
    fn default_apps_choose_the_program_of_a_kind_of_file() {
        let mut page = Page::new(Rect::sized(200, 50, 640, 500));
        let notepad = Handler { prog_id: "txtfile".into(), name: "Notepad".into(), command: "C:\\WINDOWS\\NOTEPAD.EXE %1".into() };
        let npp = Handler { prog_id: "Notepad++_file".into(), name: "Notepad++".into(), command: "\"C:\\npp\\notepad++.exe\" \"%1\"".into() };
        page.kinds = vec![Kind { ext: ".txt".into(), current: Some(notepad.clone()), choices: vec![notepad, npp.clone()] }];
        page.show_kind(".TXT");
        assert_eq!((page.tab, page.kind), (Tab::Defaults, Some(0)));
        let (x, y) = center(page.choice_rect(1));
        assert_eq!(page.click(x, y), Outcome::Choose(".txt".into(), npp));
        assert_eq!(install_date("20240131"), "2024-01-31");
        let mut surface = crate::win32::gfx::Surface::new(1024, 768, 24);
        for tab in TABS {
            page.tab = tab;
            let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
            let mut p = Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
            page.paint(&mut p);
        }
    }
}
