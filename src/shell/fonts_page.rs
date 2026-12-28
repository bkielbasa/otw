//! The Fonts page of the Settings window (#2445): the font families, each
//! with a line in the font itself and whether it is one of OTW's own
//! ("Built in"), installed for the user or for everyone; a search box; a
//! family's details (its styles, files, version and copyright from the
//! font, a sample the user types, at several sizes); "Add fonts..." (a
//! chooser in the page: a folder's font files, several marked at once);
//! Remove, asked first; and the preview of a font file not installed
//! (a double click on a .ttf, .ttc or .otf in the folder window), with
//! Install.
//!
//! The page is laid out and behaves as plain functions of its state; what
//! changes the fonts is an [`Outcome`] the shell carries out
//! (`win32::fonts::installed`). The keyboard goes through it as through
//! a panel (`panel`), and a screen reader hears each part.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use std::borrow::Cow;
use std::sync::Arc;

use super::form::{self, BUTTON_H};
use super::panel::{self, Focus, Item, KeyAct, Role};
use super::volume::{self, Entry, VolPath, Volume};
use super::{fit, settings::Section, Edit, Key, Mods, Shell};
use crate::win32::fonts::installed::{self, Listed, Refusal, Scope, User};
use crate::win32::fonts::{self, FaceData};
use crate::win32::gfx::{Rect, Rgb};
use crate::win32::theme;
use crate::win32::user::Painter;

/// The sample's sizes in the details: the em, in pixels.
pub const SIZES: [i32; 5] = [12, 18, 24, 36, 48];
/// The sample until the user types another.
pub const SAMPLE: &str = "The quick brown fox jumps over the lazy dog. 0123456789";
/// The extensions of font files (upper case, as `volume::extension`).
pub const KINDS: [&str; 3] = ["TTF", "TTC", "OTF"];

const ROW: i32 = 46;
const ENTRY_ROW: i32 = 22;
/// The em of a family's line in the list.
const LINE_EM: i32 = 17;

/// Whether a file named `name` is a font file by its name.
pub fn is_font(name: &str) -> bool {
    KINDS.contains(&volume::extension(name).as_str())
}

/// The page's parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Id {
    Search,
    Add,
    /// A family of the list (its place among those found).
    Row(u16),
    Back,
    Remove,
    /// "Remove" and "Cancel" once Remove asked.
    Yes,
    No,
    Sample,
    /// "Install" (for the user) and "Install for everyone".
    ForMe,
    ForEveryone,
    Up,
    Cancel,
    /// An entry of the chooser's folder.
    Entry(u16),
    /// "Replace" and "Skip" when a font is installed already.
    Replace,
    Skip,
}

/// What the page shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    List,
    /// A family of the list.
    Details,
    /// A font file not installed.
    Preview,
    /// "Add fonts...": a folder's font files.
    Chooser,
}

/// What the user asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    Close,
    /// "Add fonts...": show the chooser.
    Browse,
    Open(VolPath),
    Up,
    Install { files: Vec<VolPath>, scope: Scope, replace: bool },
    /// Remove the family of this name.
    Remove(String),
}

/// A family or a font file in the details.
pub struct Shown {
    pub title: String,
    /// "Built in", "Installed for me", "Not installed"...
    pub state: String,
    /// Each style's name and its face (none: OTW does not draw it).
    pub styles: Vec<(String, Option<Arc<FaceData>>)>,
    /// Lines about it: its files, version and copyright.
    pub facts: Vec<String>,
}

/// A font that is installed already, asked about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replace {
    pub name: String,
    pub files: Vec<VolPath>,
    pub scope: Scope,
}

/// "Add fonts...": a folder's subfolders and font files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chooser {
    pub folder: VolPath,
    pub title: String,
    pub entries: Vec<Entry>,
    /// The font files marked.
    pub marked: Vec<usize>,
    pub first: usize,
    pub can_go_up: bool,
}

pub struct Page {
    pub rect: Rect,
    pub families: Vec<Listed>,
    pub search: Edit,
    pub sample: Edit,
    pub view: View,
    /// The first family of those found in sight.
    pub first: usize,
    pub focus: Focus<Id>,
    /// What the last change did (or why it did not).
    pub message: Option<String>,
    pub shown: Option<Shown>,
    /// The family in the details.
    pub family: Option<String>,
    /// Remove was pressed: "Remove X?".
    pub asking: bool,
    pub replace: Option<Replace>,
    /// The font file previewed, and whether it is installed already.
    pub preview: Option<(VolPath, bool)>,
    pub chooser: Option<Chooser>,
    /// Whether the user may install for everyone.
    pub everyone: bool,
}

impl Page {
    pub fn new(rect: Rect, families: Vec<Listed>, everyone: bool) -> Self {
        Self {
            rect,
            families,
            search: Edit::new("", false),
            sample: Edit::new(SAMPLE, false),
            view: View::List,
            first: 0,
            focus: Focus::default(),
            message: None,
            shown: None,
            family: None,
            asking: false,
            replace: None,
            preview: None,
            chooser: None,
            everyone,
        }
    }

    fn left(&self) -> i32 {
        self.rect.left + 18
    }

    fn right(&self) -> i32 {
        self.rect.right - 18
    }

    fn top(&self) -> i32 {
        self.rect.top + 14
    }

    /// The families whose name has the search box's text, as places in
    /// `families`.
    pub fn found(&self) -> Vec<usize> {
        let wanted = self.search.text.trim().to_lowercase();
        (0..self.families.len()).filter(|&i| wanted.is_empty() || self.families[i].family.to_lowercase().contains(&wanted)).collect()
    }

    fn list_top(&self) -> i32 {
        self.top() + 44 + BUTTON_H + 34
    }

    /// How many families' rows fit.
    pub fn visible_rows(&self) -> usize {
        ((self.rect.bottom - 26 - self.list_top()) / ROW).max(0) as usize
    }

    fn entries_top(&self) -> i32 {
        self.top() + 44 + BUTTON_H + 34
    }

    /// How many of the chooser's entries fit.
    pub fn visible_entries(&self) -> usize {
        ((self.rect.bottom - 10 - self.entries_top()) / ENTRY_ROW).max(0) as usize
    }

    /// Where the line of the last change and its question are.
    fn message_top(&self) -> i32 {
        match self.view {
            View::List | View::Chooser => self.top() + 44 + BUTTON_H + 9,
            View::Details | View::Preview => self.top() + BUTTON_H + 7,
        }
    }

    /// Where the details' sample box is.
    fn sample_top(&self) -> i32 {
        let shown = self.shown.as_ref();
        let (styles, facts) = (shown.map_or(0, |s| s.styles.len().min(4)), shown.map_or(0, |s| s.facts.len().min(4)));
        self.top() + BUTTON_H + 30 + 26 + 20 + styles as i32 * 22 + 6 + facts as i32 * 16 + 8
    }

    /// The sample's text: what the user typed, else the usual line.
    pub fn sample_text(&self) -> &str {
        if self.sample.text.trim().is_empty() { SAMPLE } else { &self.sample.text }
    }

    /// The sizes of the details' samples that fit, with their tops.
    pub fn sample_sizes(&self) -> Vec<(i32, i32)> {
        let mut y = self.sample_top() + BUTTON_H + 12;
        let mut out = Vec::new();
        for size in SIZES {
            let height = size * 3 / 2;
            if y + height > self.rect.bottom - 8 {
                break;
            }
            out.push((size, y));
            y += height + 4;
        }
        out
    }

    /// Every part of the view shown, those out of sight too.
    pub fn all_items(&self) -> Vec<Item<Id>> {
        let (left, right, top) = (self.left(), self.right(), self.top());
        let mut items = Vec::new();
        let button = |id: Id, x: i32, y: i32, w: i32, name: &str| Item::new(id, Rect::sized(x, y, w, BUTTON_H), Role::Button, name, "");
        if let Some(replace) = &self.replace {
            let y = self.message_top() - 4;
            items.push(button(Id::Replace, right - 166, y, 80, &format!("Replace {}", replace.name)));
            items.push(button(Id::Skip, right - 80, y, 80, "Skip"));
        }
        let install = |items: &mut Vec<Item<Id>>, y: i32, enabled: bool| {
            items.push(button(Id::ForMe, right - 150 - 6 - 80, y, 80, "Install").disabled(!enabled));
            items.push(button(Id::ForEveryone, right - 150, y, 150, "Install for everyone").disabled(!enabled || !self.everyone));
        };
        match self.view {
            View::List => {
                items.push(Item::new(Id::Search, Rect::sized(left, top + 44, 240, BUTTON_H), Role::Edit, "Search fonts", self.search.text.clone()));
                items.push(button(Id::Add, right - 110, top + 44, 110, "Add fonts..."));
                for (place, &family) in self.found().iter().enumerate() {
                    let listed = &self.families[family];
                    let y = self.list_top() + (place as i32 - self.first as i32) * ROW;
                    items.push(Item::new(Id::Row(place as u16), Rect::sized(left, y, right - left, ROW - 4), Role::Button, listed.family.clone(), listed.state.label()));
                }
            }
            View::Details | View::Preview => {
                items.push(button(Id::Back, left, top, 70, "Back"));
                if self.view == View::Preview {
                    let installable = self.preview.as_ref().is_some_and(|(_, installed)| !installed) && self.shown.is_some();
                    install(&mut items, top, installable);
                } else if self.asking {
                    items.push(button(Id::Yes, right - 80 - 6 - 80, top, 80, "Remove"));
                    items.push(button(Id::No, right - 80, top, 80, "Cancel"));
                } else if self.family.as_ref().is_some_and(|name| self.families.iter().any(|f| f.family == *name && !f.files.is_empty())) {
                    items.push(button(Id::Remove, right - 90, top, 90, "Remove"));
                }
                if self.shown.as_ref().is_some_and(|s| s.styles.iter().any(|(_, face)| face.is_some())) {
                    items.push(Item::new(Id::Sample, Rect::sized(left, self.sample_top(), right - left, BUTTON_H), Role::Edit, "Sample text", self.sample.text.clone()));
                }
            }
            View::Chooser => {
                let Some(chooser) = &self.chooser else { return items };
                items.push(button(Id::Up, left, top + 44, 60, "Up").disabled(!chooser.can_go_up));
                items.push(button(Id::Cancel, left + 66, top + 44, 70, "Cancel"));
                install(&mut items, top + 44, !chooser.marked.is_empty());
                for (i, entry) in chooser.entries.iter().enumerate() {
                    let y = self.entries_top() + (i as i32 - chooser.first as i32) * ENTRY_ROW;
                    let state = if entry.is_dir { "folder" } else if chooser.marked.contains(&i) { "chosen" } else { "" };
                    items.push(Item::new(Id::Entry(i as u16), Rect::sized(left, y, right - left, ENTRY_ROW - 2), Role::Toggle, entry.name.clone(), state));
                }
            }
        }
        items
    }

    /// The parts in sight.
    pub fn items(&self) -> Vec<Item<Id>> {
        let rows = match self.view {
            View::Chooser => (self.entries_top(), self.entries_top() + self.visible_entries() as i32 * ENTRY_ROW),
            _ => (self.list_top(), self.list_top() + self.visible_rows() as i32 * ROW),
        };
        self.all_items().into_iter().filter(|i| !matches!(i.id, Id::Row(_) | Id::Entry(_)) || (i.rect.top >= rows.0 && i.rect.bottom <= rows.1)).collect()
    }

    /// Scroll so the part with the keyboard is in sight.
    fn show_focus(&mut self) {
        let (row, rows, first) = match (self.focus.id, self.chooser.as_mut()) {
            (Some(Id::Row(i)), _) => (i as usize, self.visible_rows().max(1), &mut self.first),
            (Some(Id::Entry(i)), Some(chooser)) => (i as usize, ((self.rect.bottom - 10 - (self.rect.top + 14 + 44 + BUTTON_H + 34)) / ENTRY_ROW).max(1) as usize, &mut chooser.first),
            _ => return,
        };
        if row < *first {
            *first = row;
        } else if row >= *first + rows {
            *first = row + 1 - rows;
        }
    }

    pub fn wheel(&mut self, lines: i32) {
        let scroll = |first: usize, count: usize, rows: usize| (first as i32 - lines).clamp(0, count.saturating_sub(rows) as i32) as usize;
        match self.view {
            View::List => self.first = scroll(self.first, self.found().len(), self.visible_rows()),
            View::Chooser => {
                let rows = self.visible_entries();
                if let Some(chooser) = &mut self.chooser {
                    chooser.first = scroll(chooser.first, chooser.entries.len(), rows);
                }
            }
            View::Details | View::Preview => {}
        }
    }

    // ── Behaviour ────────────────────────────────────────────────────────

    /// The families changed (a font installed or removed): the list anew;
    /// the details of a family that is gone close.
    pub fn set_families(&mut self, families: Vec<Listed>) {
        self.families = families;
        self.first = self.first.min(self.found().len().saturating_sub(1));
        if self.view == View::Details {
            match self.family.clone().and_then(|name| self.families.iter().position(|f| f.family == name)) {
                Some(family) => self.open(family),
                None => self.back(),
            }
        }
    }

    /// Show family `family` (a place in `families`) in the details.
    pub fn open(&mut self, family: usize) {
        let Some(listed) = self.families.get(family) else { return };
        self.shown = Some(shown_family(fonts::db(), listed));
        self.family = Some(listed.family.clone());
        self.view = View::Details;
        self.asking = false;
        self.focus = Focus::default();
    }

    /// Show the font file at `path` (called `name`, its `bytes`), not
    /// installed, or `error` why it is no font.
    pub fn preview(&mut self, path: VolPath, name: &str, bytes: Result<Vec<u8>, String>) {
        let (shown, installed) = shown_file(name, bytes, &self.families);
        self.message = shown.as_ref().err().cloned();
        self.shown = shown.ok();
        self.preview = Some((path, installed));
        self.family = None;
        self.view = View::Preview;
        self.asking = false;
        self.replace = None;
        self.focus = Focus::default();
    }

    /// Show the chooser on a folder.
    pub fn show_folder(&mut self, folder: VolPath, title: String, entries: Vec<Entry>, can_go_up: bool) {
        self.chooser = Some(Chooser { folder, title, entries, marked: Vec::new(), first: 0, can_go_up });
        self.view = View::Chooser;
        self.focus = Focus::default();
    }

    /// Back to the list.
    pub fn back(&mut self) {
        self.view = View::List;
        self.shown = None;
        self.family = None;
        self.preview = None;
        self.chooser = None;
        self.asking = false;
        self.focus = Focus::default();
    }

    pub fn activate(&mut self, id: Id) -> Outcome {
        match id {
            Id::Search | Id::Sample => {}
            Id::Add => return Outcome::Browse,
            Id::Row(place) => {
                if let Some(&family) = self.found().get(place as usize) {
                    self.message = None;
                    self.open(family);
                }
            }
            Id::Back | Id::Cancel => self.back(),
            Id::Remove => self.asking = true,
            Id::No => self.asking = false,
            Id::Yes => {
                self.asking = false;
                return self.family.clone().map_or(Outcome::Redraw, Outcome::Remove);
            }
            Id::ForMe | Id::ForEveryone => {
                let scope = if id == Id::ForMe { Scope::User } else { Scope::Machine };
                let files: Vec<VolPath> = match (&self.preview, &self.chooser) {
                    (Some((path, _)), _) if self.view == View::Preview => vec![path.clone()],
                    (_, Some(chooser)) => chooser.marked.iter().filter_map(|&i| chooser.entries.get(i)).map(|e| child(&chooser.folder, &e.name)).collect(),
                    _ => Vec::new(),
                };
                if !files.is_empty() {
                    return Outcome::Install { files, scope, replace: false };
                }
            }
            Id::Up => return Outcome::Up,
            Id::Entry(i) => {
                let Some(chooser) = &mut self.chooser else { return Outcome::Nothing };
                let i = i as usize;
                match chooser.entries.get(i) {
                    Some(entry) if entry.is_dir => return Outcome::Open(child(&chooser.folder, &entry.name)),
                    Some(_) if chooser.marked.contains(&i) => chooser.marked.retain(|&m| m != i),
                    Some(_) => chooser.marked.push(i),
                    None => {}
                }
            }
            Id::Replace => {
                if let Some(Replace { files, scope, .. }) = self.replace.take() {
                    return Outcome::Install { files, scope, replace: true };
                }
            }
            Id::Skip => self.replace = None,
        }
        Outcome::Redraw
    }

    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        let items = self.items();
        let Some(item) = items.iter().find(|i| i.role.focusable() && i.rect.contains(x, y)) else {
            return Outcome::Nothing;
        };
        self.focus = Focus { id: Some(item.id), ring: false };
        if !item.enabled {
            return Outcome::Redraw;
        }
        match item.id {
            Id::Search => self.search.caret_to_end(),
            Id::Sample => self.sample.caret_to_end(),
            _ => {}
        }
        self.activate(item.id)
    }

    pub fn key(&mut self, key: Key, mods: Mods) -> Outcome {
        // A text box takes what is typed; Tab, Enter, Escape and the
        // arrows up and down stay the page's.
        let typing = !matches!(key, Key::Tab | Key::Escape | Key::Enter | Key::Up | Key::Down | Key::PageUp | Key::PageDown);
        match self.focus.id {
            Some(Id::Search) if typing && self.search.key(key, mods) => {
                self.first = 0;
                return Outcome::Redraw;
            }
            Some(Id::Sample) if typing && self.sample.key(key, mods) => return Outcome::Redraw,
            _ => {}
        }
        if key == Key::Escape && self.view != View::List {
            self.back();
            return Outcome::Redraw;
        }
        let items = self.all_items();
        let outcome = match panel::key(&items, &mut self.focus, key, mods) {
            KeyAct::Nothing => Outcome::Nothing,
            KeyAct::Moved => Outcome::Redraw,
            KeyAct::Close => Outcome::Close,
            KeyAct::Back => Outcome::Nothing,
            KeyAct::Activate(id) => self.activate(id),
            KeyAct::Set(..) | KeyAct::Step(..) => Outcome::Nothing,
        };
        self.show_focus();
        outcome
    }

    /// The text box with the keyboard, and where it is.
    pub fn text_box(&self) -> Option<(&Edit, Rect)> {
        let id = self.focus.id.filter(|id| matches!(id, Id::Search | Id::Sample))?;
        let rect = self.items().into_iter().find(|i| i.id == id)?.rect;
        Some((if id == Id::Search { &self.search } else { &self.sample }, rect))
    }

    pub fn text_box_mut(&mut self) -> Option<&mut Edit> {
        match self.focus.id.filter(|id| self.items().iter().any(|i| i.id == *id))? {
            Id::Search => Some(&mut self.search),
            Id::Sample => Some(&mut self.sample),
            _ => None,
        }
    }

    /// What a screen reader says for the part with the keyboard.
    pub fn spoken(&self) -> Option<String> {
        self.focus.item(&self.all_items()).map(panel::describe)
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub fn paint(&self, p: &mut Painter<'_>) {
        let r = self.rect;
        p.fill(r, theme::surface());
        let (left, top, width) = (self.left(), self.top(), self.right() - self.left());
        let items = self.items();
        let focused = |id: Id| self.focus.id == Some(id);
        for item in &items {
            match item.id {
                Id::Search | Id::Sample => {
                    let edit = if item.id == Id::Search { &self.search } else { &self.sample };
                    form::field(p, item.rect, edit, focused(item.id), true);
                    if edit.text.is_empty() && !focused(item.id) {
                        p.utext(item.rect.left + 5, item.rect.top + (item.rect.height() - 13) / 2, &item.name, theme::text_dim(), false);
                    }
                }
                Id::Row(place) => self.paint_row(p, item, place as usize),
                Id::Entry(_) => {
                    let chosen = item.state == "chosen";
                    if chosen {
                        theme::rounded(p, item.rect, 3, theme::selection());
                    }
                    let name = if item.state == "folder" { format!("{}\\", item.name) } else { item.name.clone() };
                    let mark = Rect::sized(item.rect.left + 4, item.rect.top + (item.rect.height() - 12) / 2, 12, 12);
                    if item.state != "folder" {
                        theme::rounded_box(p, mark, 2, if chosen { theme::accent_strong() } else { theme::well() }, theme::border());
                    }
                    p.utext(item.rect.left + 24, item.rect.top + (item.rect.height() - 13) / 2, &fit(&name, width - 30), theme::text(), item.state == "folder");
                }
                Id::ForMe | Id::Yes | Id::Replace => form::button(p, item.rect, item.name.split(' ').next().unwrap_or_default(), true, item.enabled),
                _ => form::button(p, item.rect, &item.name, false, item.enabled),
            }
        }
        // The last change, or the question about a font that is there.
        let line = match &self.replace {
            Some(replace) => Some(format!("{} is already installed. Replace it?", replace.name)),
            None => self.message.clone(),
        };
        if let Some(line) = line {
            let room = if self.replace.is_some() { width - 180 } else { width };
            p.utext(left, self.message_top(), &fit(&line, room), theme::text(), false);
        }
        match self.view {
            View::List => {
                p.utext(left, top, Section::Fonts.title(), theme::text(), true);
                p.utext(left, top + 18, &fit(Section::Fonts.summary(), width), theme::text_dim(), false);
                let (found, all) = (self.found().len(), self.families.len());
                let count = if found == all { format!("{all} fonts") } else { format!("{found} of {all} fonts") };
                p.utext(left, r.bottom - 22, &count, theme::text_dim(), false);
            }
            View::Chooser => {
                p.utext(left, top, "Add fonts", theme::text(), true);
                let title = self.chooser.as_ref().map_or("", |c| c.title.as_str());
                p.utext(left, top + 18, &fit(&format!("Choose the font files in {title} (.ttf, .ttc, .otf)."), width), theme::text_dim(), false);
            }
            View::Details | View::Preview => self.paint_details(p),
        }
        if let Some(item) = self.focus.ring.then(|| self.focus.item(&items)).flatten() {
            panel::ring(p, item.rect, panel::Scale::NORMAL);
        }
    }

    /// A family's row: its name, where it is from, and a line in it.
    fn paint_row(&self, p: &mut Painter<'_>, item: &Item<Id>, place: usize) {
        let Some(listed) = self.found().get(place).and_then(|&family| self.families.get(family)) else { return };
        let row = item.rect;
        theme::rounded_box(p, row, 4, theme::well(), theme::border());
        let label = listed.state.label();
        let label_w = glyphs::width(label);
        p.utext(row.right - 10 - label_w, row.top + 5, label, theme::text_dim(), false);
        p.utext(row.left + 10, row.top + 5, &fit(&listed.family, row.width() - 40 - label_w), theme::text(), true);
        match listed.faces.first() {
            Some(&face) => {
                let face = fonts::db().face_data(face);
                sample_line(p, &face, row.left + 10, row.top + 21, LINE_EM, row.width() - 20, &sample_for(&face, self.sample_text()), theme::text());
            }
            None => {
                p.utext(row.left + 10, row.top + 23, "No preview: OTW cannot draw this font.", theme::text_dim(), false);
            }
        }
    }

    /// The details of a family or a font file.
    fn paint_details(&self, p: &mut Painter<'_>) {
        let (left, width) = (self.left(), self.right() - self.left());
        let Some(shown) = &self.shown else { return };
        let mut y = self.top() + BUTTON_H + 30;
        p.utext_sized(left, y, &fit(&shown.title, width), theme::text(), true, 16);
        y += 26;
        let state = if self.asking { format!("Remove {}? Programs that use it will draw another font.", shown.title) } else { shown.state.clone() };
        p.utext(left, y, &fit(&state, width), theme::text_dim(), false);
        y += 20;
        for (name, face) in shown.styles.iter().take(4) {
            p.utext(left, y + 3, &fit(name, 150), theme::text(), false);
            match face {
                Some(face) => sample_line(p, face, left + 160, y, LINE_EM, width - 160, &readable(face, name), theme::text()),
                None => {
                    p.utext(left + 160, y + 3, "no preview", theme::text_dim(), false);
                }
            }
            y += 22;
        }
        y += 6;
        for fact in shown.facts.iter().take(4) {
            p.utext(left, y, &fit(fact, width), theme::text_dim(), false);
            y += 16;
        }
        let Some(face) = shown.styles.iter().find_map(|(_, face)| face.as_ref()) else {
            p.utext(left, y + 8, "No preview: OTW cannot draw this font.", theme::text(), false);
            return;
        };
        for (size, top) in self.sample_sizes() {
            p.utext(left, top + (size - 10).max(0) / 2, &size.to_string(), theme::text_dim(), false);
            sample_line(p, face, left + 30, top, size, width - 30, &sample_for(face, self.sample_text()), theme::text());
        }
    }
}

/// `name` in `folder`.
fn child(folder: &[String], name: &str) -> VolPath {
    let mut path = folder.to_vec();
    path.push(name.to_string());
    path
}

/// A font's string `id` from its `name` table alone.
fn name_of(table: &[u8], id: u16) -> Option<String> {
    fonts::name_string(table, (0, table.len()), id).map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

/// The details of a family of the list: its styles, the installed files
/// it comes from, and its version and copyright from the font.
pub fn shown_family(db: &fonts::FontDb, listed: &Listed) -> Shown {
    let styles = match listed.faces.is_empty() {
        true => vec![(listed.family.clone(), None)],
        false => listed.faces.iter().map(|&face| (db.faces[face].face_name.clone(), Some(db.face_data(face)))).collect(),
    };
    let mut facts: Vec<String> = listed.files.iter().map(|file| format!("File: {file}")).collect();
    if let Some((_, table)) = listed.faces.first().and_then(|&face| db.table(face, b"name")) {
        facts.extend(name_of(&table, 5));
        facts.extend(name_of(&table, 0));
    }
    let count = listed.faces.len();
    let state = if count > 1 { format!("{} - {count} styles", listed.state.label()) } else { listed.state.label().to_string() };
    Shown { title: listed.family.clone(), state, styles, facts }
}

/// The details of a font file called `name` (its bytes, or why they
/// could not be read) beside the `families` there are, and whether it is
/// installed already; why it is not a font otherwise.
pub fn shown_file(name: &str, bytes: Result<Vec<u8>, String>, families: &[Listed]) -> (Result<Shown, String>, bool) {
    let bytes = match bytes {
        Ok(bytes) => bytes,
        Err(error) => return (Err(error), false),
    };
    let checked = match installed::check(&bytes) {
        Ok(checked) => checked,
        Err(refusal) => return (Err(format!("{name}: {}", refusal.message())), false),
    };
    let own = |family: &str| families.iter().any(|f| f.family.eq_ignore_ascii_case(family));
    let installed = checked.faces.iter().all(|face| {
        let db = fonts::db();
        own(&face.family) && db.faces.iter().any(|f| f.full_name.eq_ignore_ascii_case(&face.full) || (f.win_family.eq_ignore_ascii_case(&face.family) && f.win_subfamily.eq_ignore_ascii_case(&face.style)))
    });
    let faces = if checked.drawable { crate::win32::ttfont::parse_faces(bytes) } else { Vec::new() };
    let styles = checked
        .faces
        .iter()
        .map(|names| {
            let face = faces.iter().find(|(face, _)| face.win_family == names.family && face.win_subfamily == names.style).map(|(_, data)| data.clone());
            (names.full.clone(), face)
        })
        .collect();
    let mut facts = vec![format!("File: {name}")];
    facts.extend(checked.faces.first().map(|f| f.version.clone()).filter(|v| !v.is_empty()));
    facts.extend(checked.faces.first().map(|f| f.copyright.clone()).filter(|c| !c.is_empty()));
    let state = if installed { "Already installed" } else { "Not installed" };
    (Ok(Shown { title: checked.title(), state: state.to_string(), styles, facts }), installed)
}

/// The samples of fonts made for other scripts than Latin: characters
/// Chinese and Japanese share, Hangul, and emoji.
const OTHER_SAMPLES: [&str; 3] = ["天地人山水火木金土日月春夏秋冬", "가나다라마바사아자차카타파하", "😀😎🐱🌍🌸🍎🚗🎵📷💡"];

/// The sample `text` for `face`: what the user typed as it is, the usual
/// line ([`SAMPLE`]) in characters the font has.
pub fn sample_for<'a>(face: &FaceData, text: &'a str) -> Cow<'a, str> {
    if text == SAMPLE { readable(face, text) } else { Cow::Borrowed(text) }
}

/// `text`, or characters `face` has when it has no glyph for most of
/// `text`'s letters and digits, which would be a row of boxes (#2518).
pub fn readable<'a>(face: &FaceData, text: &'a str) -> Cow<'a, str> {
    let has = |c: char| face.glyph_index(c as u32) != 0;
    let written = || text.chars().filter(|c| c.is_alphanumeric());
    if written().filter(|&c| !has(c)).count() * 2 <= written().count() {
        return Cow::Borrowed(text);
    }
    if let Some(other) = OTHER_SAMPLES.iter().find(|other| other.chars().all(has)) {
        return Cow::Borrowed(other);
    }
    // The first it has: letters, or (a font of symbols) anything.
    let mut all: Vec<char> = face.characters().iter().filter(|(_, &glyph)| glyph != 0).filter_map(|(&code, _)| char::from_u32(code)).filter(|c| !c.is_whitespace() && !c.is_control()).collect();
    all.sort_unstable();
    let letters: String = all.iter().filter(|c| c.is_alphabetic()).take(24).collect();
    Cow::Owned(if letters.chars().count() >= 8 { letters } else { all.iter().take(24).collect() })
}

/// How many of `text`'s characters fit in `width` pixels in `face` with
/// an em of `em` pixels, each with its glyph and where its pen is.
pub fn sample_glyphs(face: &FaceData, text: &str, em: i32, width: i32) -> Vec<(u16, f32, f32)> {
    let scale = em as f32 / f32::from(face.units_per_em.max(1));
    let mut glyphs = Vec::new();
    let mut pen = 0.0f32;
    for c in text.chars() {
        let glyph = face.glyph_index(c as u32);
        let advance = f32::from(face.horizontal(glyph).0) * scale;
        if pen + advance > width as f32 {
            break;
        }
        glyphs.push((glyph, pen, 0.0));
        pen += advance;
    }
    glyphs
}

/// `text` in a font's own glyphs: the em `em` pixels with its top at
/// `y`, what fits in `width`. A character the font lacks is its missing
/// glyph.
pub fn sample_line(p: &mut Painter<'_>, face: &FaceData, x: i32, y: i32, em: i32, width: i32, text: &str, color: Rgb) {
    // Zoomed (#1802): at the zoom's size, at its place on the screen.
    if p.zoom.active() {
        let zoom = p.zoom;
        let (em, width) = (em * zoom.percent / 100, width * zoom.percent / 100);
        return p.unzoomed(|p| sample_line(p, face, zoom.map_x(x), zoom.map_y(y), em, width, text, color));
    }
    let glyphs = sample_glyphs(face, text, em, width);
    let scale = em as f32 / f32::from(face.units_per_em.max(1));
    let drawn = fonts::render(face, &glyphs, [scale, 0.0, 0.0, scale]);
    let wide = (drawn.right - drawn.left).max(0) as usize;
    if wide == 0 {
        return;
    }
    // The baseline four fifths of the em down.
    let (left, top) = (x + drawn.left, y + em * 4 / 5 + drawn.top);
    for (row, line) in drawn.coverage.chunks(wide).enumerate() {
        for (col, &cover) in line.iter().enumerate() {
            if cover == 0 {
                continue;
            }
            let (px, py) = (left + col as i32, top + row as i32);
            let Some(under) = p.surface.get(px + p.ox, py + p.oy) else { continue };
            let c = u32::from(cover);
            let mix = |shift: u32| ((((color >> shift) & 0xFF) * c + ((under >> shift) & 0xFF) * (255 - c) + 127) / 255) << shift;
            p.pixel(px, py, mix(16) | mix(8) | mix(0));
        }
    }
}

// ── The shell's side ─────────────────────────────────────────────────────

impl Shell {
    /// The user fonts are installed for: the one logged on.
    pub(super) fn fonts_user(&self) -> User {
        let token = self.user.clone().unwrap_or_else(crate::win32::security::Token::legacy);
        let local = crate::win32::security::profile::Folders::of(&token).local;
        User { hkcu: token.hkcu().join("\\"), local }
    }

    /// The fonts the registry names for everyone and for the user logged
    /// on are in use: at the start and at a log-on.
    pub(super) fn load_fonts(&mut self) {
        let user = self.fonts_user();
        installed::load(Some(&user), false);
    }

    fn fonts_page(&mut self) -> Option<&mut Page> {
        self.settings.as_mut().and_then(|w| w.fonts.as_mut())
    }

    /// Show the Fonts page, its list as the fonts are now.
    pub(super) fn show_fonts(&mut self) {
        let user = self.fonts_user();
        let families = installed::list(fonts::db(), Some(&user));
        let token = self.acting_token();
        let everyone = token.elevated || token.is_legacy();
        let Some(window) = self.settings.as_mut() else { return };
        let rect = window.content_rect();
        match &mut window.fonts {
            Some(page) => {
                page.rect = rect;
                page.everyone = everyone;
                page.set_families(families);
            }
            None => window.fonts = Some(Page::new(rect, families, everyone)),
        }
    }

    /// Whether the font preview opens the file at `path`: a font file no
    /// program is registered for.
    pub(super) fn font_preview_opens(&self, path: &[String]) -> bool {
        path.last().is_some_and(|name| is_font(name)) && self.association(path).is_none()
    }

    /// Open the font file at `path` in the Fonts page's preview: its
    /// name, version, a sample at several sizes, and Install.
    pub(super) fn preview_font(&mut self, path: VolPath) {
        let Some(volume) = self.volume.clone() else { return };
        self.open_settings(Section::Fonts);
        let name = path.last().cloned().unwrap_or_default();
        let bytes = self.font_file(&volume, &path);
        if let Some(page) = self.fonts_page() {
            page.preview(path, &name, bytes);
        }
    }

    /// A font file's bytes: not read when it is too big to be one.
    fn font_file(&self, volume: &Volume, path: &[String]) -> Result<Vec<u8>, String> {
        let name = path.last().map_or("", String::as_str);
        match volume.entry(path) {
            Some(entry) if entry.size > installed::MAX_FONT_BYTES as u64 => Err(format!("{name}: {}", Refusal::TooBig.message())),
            _ => volume.read(path).map_err(|error| format!("{name}: {error}")),
        }
    }

    /// The chooser shows `folder`: its subfolders and font files.
    fn fonts_browse_to(&mut self, folder: VolPath) {
        let Some(volume) = self.volume.clone() else { return };
        let folder = Volume::normalize(folder);
        let listed = volume.list(&folder).map(|entries| entries.into_iter().filter(|e| e.is_dir || is_font(&e.name)).collect::<Vec<_>>());
        let title = if Volume::is_computer(&folder) { "My Computer".to_string() } else { volume.guest_path(&folder) };
        let can_go_up = volume.parent(&folder).is_some();
        let Some(page) = self.fonts_page() else { return };
        match listed {
            Ok(entries) => page.show_folder(folder, title, entries, can_go_up),
            Err(error) => page.message = Some(error),
        }
    }

    /// Where "Add fonts..." starts: the user's Downloads, else their
    /// documents, else drive C:.
    fn fonts_folder(&self) -> VolPath {
        let token = self.user.clone().unwrap_or_else(crate::win32::security::Token::legacy);
        let folders = crate::win32::security::profile::Folders::of(&token);
        let found = [&folders.downloads, &folders.documents]
            .into_iter()
            .filter_map(|folder| super::personalise::volume_path(folder))
            .find(|path| self.volume.as_ref().is_some_and(|v| v.is_dir(path)));
        found.unwrap_or_default()
    }

    /// Install the font files `files` for the user or for everyone. One
    /// that is installed already is asked about (unless `replace`); what
    /// is no font is said.
    fn install_fonts(&mut self, files: Vec<VolPath>, scope: Scope, replace: bool) {
        let Some(volume) = self.volume.clone() else { return };
        let user = self.fonts_user();
        let (mut done, mut said, mut asked): (Vec<String>, Vec<String>, Option<Replace>) = (Vec::new(), Vec::new(), None);
        for path in &files {
            let name = path.last().cloned().unwrap_or_default();
            let result = match self.font_file(&volume, path) {
                Ok(bytes) => installed::install(&name, &bytes, scope, &user, replace).map_err(|refusal| match refusal {
                    Refusal::Exists(font) => {
                        match &mut asked {
                            Some(asked) => asked.files.push(path.clone()),
                            None => asked = Some(Replace { name: font, files: vec![path.clone()], scope }),
                        }
                        None
                    }
                    refusal => Some(format!("{name}: {}", refusal.message())),
                }),
                Err(error) => Err(Some(error)),
            };
            match result {
                Ok(font) if font.drawable => done.push(font.value),
                Ok(font) => said.push(format!("{} is installed for programs that draw it themselves; OTW cannot preview it.", font.value)),
                Err(Some(error)) => said.push(error),
                Err(None) => {}
            }
        }
        let message = match (done.len(), said.first()) {
            (_, Some(said)) => Some(said.clone()),
            (0, None) => None,
            (1, None) => Some(format!("Installed {}.", done[0])),
            (n, None) => Some(format!("Installed {n} fonts.")),
        };
        self.show_fonts();
        let Some(page) = self.fonts_page() else { return };
        if !done.is_empty() || asked.is_none() {
            page.back();
        }
        page.message = message;
        page.replace = asked;
    }

    /// Remove the installed files of the family called `family`.
    fn remove_fonts(&mut self, family: &str) {
        let user = self.fonts_user();
        let files = self.fonts_page().and_then(|page| page.families.iter().find(|f| f.family == family).map(|f| f.files.clone())).unwrap_or_default();
        let refused = files.iter().filter_map(|file| installed::remove(file, &user).err()).next();
        self.show_fonts();
        if let Some(page) = self.fonts_page() {
            page.back();
            page.message = Some(refused.map_or_else(|| format!("Removed {family}."), |refusal| refusal.message()));
        }
    }

    pub(super) fn fonts_outcome(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Nothing | Outcome::Redraw => {}
            Outcome::Close => self.close_settings(),
            Outcome::Browse => {
                let start = self.fonts_folder();
                self.fonts_browse_to(start);
            }
            Outcome::Open(folder) => self.fonts_browse_to(folder),
            Outcome::Up => {
                let parent = self.fonts_page().and_then(|page| page.chooser.as_ref().map(|c| c.folder.clone())).and_then(|folder| self.volume.as_ref()?.parent(&folder));
                if let Some(parent) = parent {
                    self.fonts_browse_to(parent);
                }
            }
            Outcome::Install { files, scope, replace } => self.install_fonts(files, scope, replace),
            Outcome::Remove(family) => self.remove_fonts(&family),
        }
    }
}
