//! Cascading popup menus: the Menu button's menu (with its search field),
//! menu-bar dropdowns and context menus, drawn dark and flat. Pure layout
//! and interaction state; the shell paints them with [`paint`].

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use crate::{
    win32::gfx::Rect,
    win32::theme,
    win32::user::Painter,
};

use super::{
    icons::{self, Bitmap},
    panel::Scale,
    volume::VolPath,
};

/// What choosing a menu item does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Minimize,
    Maximize,
    Restore,
    Open(VolPath),
    Explore(VolPath),
    OpenSelection,
    NewFolder,
    NewTextDocument,
    Delete,
    Rename,
    Cut,
    Copy,
    Paste,
    /// Shortcuts to the files on the clipboard, made here (#705).
    PasteShortcut,
    Properties,
    Refresh,
    SelectAll,
    /// Compress the selection into a ZIP file beside it.
    CompressZip,
    /// Extract a ZIP file: into a folder asked for, or where it is.
    ExtractAll(VolPath),
    ExtractHere(VolPath),
    Up,
    Close,
    Run,
    /// Run a command as the Run dialog does (the Menu button's search).
    RunText(String),
    Firewall,
    /// The User Accounts window.
    Users,
    /// The Settings window, on a section (its first one: `None`).
    Settings(Option<super::settings::Section>),
    /// Settings' Apps, on one of its tabs (Default apps, Startup apps).
    AppsTab(super::apps::Tab),
    /// Start a program (or a shortcut's) with an administrator's rights.
    RunAsAdmin(VolPath),
    /// Make a picture the desktop's background.
    SetWallpaper(VolPath),
    /// Task Manager.
    TaskManager,
    /// Open a document with the program of a class (Open with).
    OpenWith(VolPath, String),
    /// Settings' Default apps, on a kind of file (`.txt`).
    ChooseDefault(String),
    Lock,
    LogOff,
    Sleep,
    Restart,
    ShutDown,
    About,
    /// Cut, Copy, Paste, Delete or Select all in the shell's own text box
    /// that has the keyboard (its right-click menu, #618).
    Field(super::EditCommand),
    /// The taskbar's and the Menu's: a window, a program, a pin (#1797).
    Dock(super::dock::Action),
}

#[derive(Clone, Debug)]
pub enum Kind {
    Command(Command),
    Submenu(Vec<Item>),
    Separator,
}

#[derive(Clone, Debug)]
pub struct Item {
    /// Label with an `&` before the mnemonic character.
    pub label: String,
    /// Shortcut-key text shown right-aligned, e.g. `Del`.
    pub accel: String,
    pub kind: Kind,
    pub enabled: bool,
    pub default: bool,
    pub icon: Option<Bitmap>,
    pub overlay: bool,
}

impl Item {
    pub fn command(label: &str, command: Command) -> Self {
        Self {
            label: label.into(),
            accel: String::new(),
            kind: Kind::Command(command),
            enabled: true,
            default: false,
            icon: None,
            overlay: false,
        }
    }

    pub fn submenu(label: &str, items: Vec<Item>) -> Self {
        Self {
            kind: Kind::Submenu(items),
            ..Self::command(label, Command::Refresh)
        }
    }

    pub fn separator() -> Self {
        Self {
            kind: Kind::Separator,
            ..Self::command("", Command::Refresh)
        }
    }

    /// The placeholder Windows shows in an empty submenu.
    pub fn empty() -> Self {
        Self {
            enabled: false,
            ..Self::command("(Empty)", Command::Refresh)
        }
    }

    pub fn accel(mut self, accel: &str) -> Self {
        self.accel = accel.into();
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn default_item(mut self) -> Self {
        self.default = true;
        self
    }

    pub fn icon(mut self, icon: Bitmap, overlay: bool) -> Self {
        self.icon = Some(icon);
        self.overlay = overlay;
        self
    }

    fn selectable(&self) -> bool {
        !matches!(self.kind, Kind::Separator)
    }

    fn mnemonic(&self) -> Option<char> {
        let bytes = self.label.as_bytes();
        bytes
            .windows(2)
            .find(|pair| pair[0] == b'&' && pair[1] != b'&')
            .map(|pair| (pair[1] as char).to_ascii_lowercase())
    }

    fn first_letter(&self) -> Option<char> {
        self.label
            .chars()
            .find(|c| *c != '&')
            .map(|c| c.to_ascii_lowercase())
    }
}

/// How a menu level is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// Rows with 16x16 icons.
    Icons,
    /// The Menu button's top level: a search field above tall rows.
    Start,
    /// Plain text rows, like an application's menus.
    Plain,
}

const SEPARATOR_HEIGHT: i32 = 9;
/// Space above the rows of the Menu button's menu, for the search field.
pub const SEARCH_HEADER: i32 = 46;
/// Width of the Menu button's menu.
pub const START_WIDTH: i32 = 320;
/// Room between a level's outline and its rows.
const PAD: i32 = 4;

struct Level {
    items: Vec<Item>,
    style: Style,
    rect: Rect,
    rows: Vec<Rect>,
    accel_x: i32,
    hot: Option<usize>,
    /// The user's scale (a text box's menu over a panel drawn at it);
    /// 100 % for the shell's other menus.
    scale: Scale,
}

fn row_height(style: Style) -> i32 {
    match style {
        Style::Start => 28,
        Style::Icons => 22,
        Style::Plain => 20,
    }
}

fn label_x(style: Style) -> i32 {
    match style {
        Style::Start => PAD + 36,
        Style::Icons => PAD + 28,
        Style::Plain => PAD + 22,
    }
}

/// A label's width (its `&`s not drawn) in the menu's face.
fn width_of(text: &str, scale: Scale) -> i32 {
    if scale == Scale::NORMAL {
        return glyphs::mnemonic_width(text);
    }
    glyphs::mnemonic_width_in(crate::win32::gfx::pick_face(scale.text(13), false), text)
}

impl Level {
    fn scaled(items: Vec<Item>, style: Style, scale: Scale) -> Self {
        let s = scale;
        let label_width = items
            .iter()
            .map(|item| width_of(&item.label, s))
            .max()
            .unwrap_or(0);
        let accel_width = items
            .iter()
            .map(|item| width_of(&item.accel, s))
            .max()
            .unwrap_or(0);
        let gap = if accel_width > 0 { s.px(24) } else { 0 };
        let mut width = s.px(label_x(style)) + label_width + gap + accel_width + s.px(24 + PAD);
        let mut y = s.px(PAD);
        if style == Style::Start {
            width = width.max(s.px(START_WIDTH));
            y += s.px(SEARCH_HEADER);
        }
        let mut rows = Vec::with_capacity(items.len());
        let left = s.px(PAD);
        for item in &items {
            let height = if matches!(item.kind, Kind::Separator) {
                s.px(SEPARATOR_HEIGHT)
            } else {
                s.px(row_height(style))
            };
            rows.push(Rect::new(left, y, width - s.px(PAD), y + height));
            y += height;
        }
        Self {
            accel_x: s.px(label_x(style)) + label_width + gap,
            items,
            style,
            rect: Rect::sized(0, 0, width.max(s.px(80)), y + s.px(PAD)),
            rows,
            hot: None,
            scale,
        }
    }

    fn place(&mut self, x: i32, y: i32) {
        self.rect = Rect::sized(x, y, self.rect.width(), self.rect.height());
    }

    fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| row.offset(self.rect.left, self.rect.top).contains(x, y))
    }

    fn screen_row(&self, index: usize) -> Rect {
        self.rows[index].offset(self.rect.left, self.rect.top)
    }
}

/// Where a menu opens.
#[derive(Clone, Copy, Debug)]
pub enum Anchor {
    /// Top-left at a point (context menus, flipped to stay on screen).
    Point(i32, i32),
    /// Below a menu-bar item.
    Below(Rect),
    /// Bottom-left at a point (the Start menu, above the taskbar).
    Above(i32, i32),
}

/// Result of feeding input to a menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing visible changed.
    None,
    /// The highlight or the open submenus changed.
    Changed,
    Chosen(Command),
    /// The menu should close (Escape at the top, or a click outside).
    Dismiss,
    /// Left/Right past the top level: switch to the neighbouring menu-bar menu.
    Previous,
    Next,
}

pub struct Menu {
    levels: Vec<Level>,
    screen: (i32, i32),
    /// What is typed in the search field of the Menu button's menu.
    pub search: String,
}

impl Menu {
    pub fn open(items: Vec<Item>, style: Style, anchor: Anchor, screen: (i32, i32)) -> Self {
        Self::open_scaled(items, style, anchor, screen, Scale::NORMAL)
    }

    /// A menu drawn at the user's scale (over a panel drawn at it).
    pub fn open_scaled(items: Vec<Item>, style: Style, anchor: Anchor, screen: (i32, i32), scale: Scale) -> Self {
        let mut level = Level::scaled(items, style, scale);
        let (w, h) = (level.rect.width(), level.rect.height());
        let (x, y) = match anchor {
            Anchor::Point(x, y) => (
                if x + w > screen.0 { x - w } else { x },
                if y + h > screen.1 { y - h } else { y },
            ),
            Anchor::Below(rect) => (rect.left, rect.bottom),
            Anchor::Above(x, bottom) => (x, bottom - h),
        };
        level.place(
            x.clamp(0, (screen.0 - w).max(0)),
            y.clamp(0, (screen.1 - h).max(0)),
        );
        Self {
            levels: vec![level],
            screen,
            search: String::new(),
        }
    }

    /// The search field of a Menu-button menu, in screen coordinates.
    pub fn search_rect(&self) -> Option<Rect> {
        let level = self.levels.first().filter(|l| l.style == Style::Start)?;
        let (r, s) = (level.rect, level.scale);
        Some(Rect::new(
            r.left + s.px(10),
            r.top + s.px(10),
            r.right - s.px(10),
            r.top + s.px(SEARCH_HEADER - 6),
        ))
    }

    /// The scale it is drawn at.
    pub fn scale(&self) -> Scale {
        self.levels[0].scale
    }

    /// The top level's items, for tests.
    #[cfg(test)]
    pub fn items(&self) -> &[Item] {
        &self.levels[0].items
    }

    /// The labels of the top level's items, for tests.
    pub fn labels(&self) -> Vec<&str> {
        self.levels[0]
            .items
            .iter()
            .map(|item| item.label.as_str())
            .collect()
    }

    /// Highlight the first item that can be chosen (a search's best match).
    pub fn highlight_first(&mut self) {
        let level = &mut self.levels[0];
        level.hot = level
            .items
            .iter()
            .position(|item| item.selectable() && item.enabled);
        self.levels.truncate(1);
    }

    /// The level's screen rectangle, for tests.
    pub fn rect(&self) -> Rect {
        self.levels[0].rect
    }

    /// Whether a point is over any open level.
    pub fn contains(&self, x: i32, y: i32) -> bool {
        self.levels.iter().any(|level| level.rect.contains(x, y))
    }

    pub fn depth(&self) -> usize {
        self.levels.len()
    }

    /// The command of the innermost level's highlighted item.
    pub fn hot_command(&self) -> Option<Command> {
        let level = self.levels.last()?;
        match &level.items[level.hot?].kind {
            Kind::Command(command) => Some(command.clone()),
            _ => None,
        }
    }

    /// The command of the item at (x, y), in any open level.
    pub fn command_at(&self, x: i32, y: i32) -> Option<Command> {
        let level = self.levels.iter().rev().find(|level| level.rect.contains(x, y))?;
        match &level.items[level.row_at(x, y)?].kind {
            Kind::Command(command) => Some(command.clone()),
            _ => None,
        }
    }

    /// The highlighted item of the innermost level, for tests.
    pub fn hot_label(&self) -> Option<&str> {
        let level = self.levels.last()?;
        level.hot.map(|index| level.items[index].label.as_str())
    }

    /// Screen rectangle of the item labelled `label` in any open level.
    pub fn item_rect(&self, label: &str) -> Option<Rect> {
        self.levels.iter().find_map(|level| {
            level
                .items
                .iter()
                .position(|item| item.label.replace('&', "") == label)
                .map(|index| level.screen_row(index))
        })
    }

    fn open_child(&mut self, level: usize, index: usize, highlight_first: bool) {
        self.levels.truncate(level + 1);
        let parent = &self.levels[level];
        let Kind::Submenu(items) = &parent.items[index].kind else {
            return;
        };
        let items = if items.is_empty() {
            vec![Item::empty()]
        } else {
            items.clone()
        };
        let row = parent.screen_row(index);
        let parent_rect = parent.rect;
        let s = parent.scale;
        let mut child = Level::scaled(items, Style::Icons, s);
        let (w, h) = (child.rect.width(), child.rect.height());
        let x = if parent_rect.right - s.px(2) + w <= self.screen.0 {
            parent_rect.right - s.px(2)
        } else {
            (parent_rect.left - w + s.px(2)).max(0)
        };
        let y = (row.top - s.px(PAD)).min(self.screen.1 - h).max(0);
        child.place(x, y);
        if highlight_first {
            child.hot = child.items.iter().position(Item::selectable);
        }
        self.levels.push(child);
    }

    fn set_hot(&mut self, level: usize, index: Option<usize>) -> bool {
        if self.levels[level].hot == index
            && self.levels.len() == level + 1 + usize::from(self.opens_child(level, index))
        {
            return false;
        }
        self.levels[level].hot = index;
        self.levels.truncate(level + 1);
        if let Some(index) = index {
            if self.opens_child(level, Some(index)) {
                self.open_child(level, index, false);
            }
        }
        true
    }

    fn opens_child(&self, level: usize, index: Option<usize>) -> bool {
        index.is_some_and(|index| {
            let item = &self.levels[level].items[index];
            item.enabled && matches!(item.kind, Kind::Submenu(_))
        })
    }

    /// Pointer motion: highlight the row under the pointer and open its
    /// submenu, like Windows does after hovering.
    pub fn hover(&mut self, x: i32, y: i32) -> Outcome {
        for level in (0..self.levels.len()).rev() {
            if !self.levels[level].rect.contains(x, y) {
                continue;
            }
            let row = self.levels[level]
                .row_at(x, y)
                .filter(|&index| self.levels[level].items[index].selectable());
            // Keep an open submenu while crossing its parent's separators.
            if row.is_none() {
                return Outcome::None;
            }
            return if self.set_hot(level, row) {
                Outcome::Changed
            } else {
                Outcome::None
            };
        }
        Outcome::None
    }

    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        for level in (0..self.levels.len()).rev() {
            if !self.levels[level].rect.contains(x, y) {
                continue;
            }
            let Some(index) = self.levels[level].row_at(x, y) else {
                return Outcome::None;
            };
            return self.activate(level, index);
        }
        Outcome::Dismiss
    }

    fn activate(&mut self, level: usize, index: usize) -> Outcome {
        let item = self.levels[level].items[index].clone();
        if !item.enabled {
            return Outcome::None;
        }
        match item.kind {
            Kind::Command(command) => Outcome::Chosen(command),
            Kind::Submenu(_) => {
                self.levels[level].hot = Some(index);
                self.open_child(level, index, true);
                Outcome::Changed
            }
            Kind::Separator => Outcome::None,
        }
    }

    fn step(&mut self, delta: isize) -> Outcome {
        let level = self.levels.len() - 1;
        let items = &self.levels[level].items;
        let count = items.len() as isize;
        if count == 0 {
            return Outcome::None;
        }
        let mut index = self.levels[level]
            .hot
            .map(|i| i as isize)
            .unwrap_or(if delta > 0 { -1 } else { count });
        for _ in 0..count {
            index = (index + delta).rem_euclid(count);
            if items[index as usize].selectable() {
                self.levels[level].hot = Some(index as usize);
                return Outcome::Changed;
            }
        }
        Outcome::None
    }

    pub fn key(&mut self, key: super::Key) -> Outcome {
        use super::Key;
        let level = self.levels.len() - 1;
        match key {
            Key::Down => self.step(1),
            Key::Up => self.step(-1),
            Key::Right => match self.levels[level].hot {
                Some(index) if self.opens_child(level, Some(index)) => {
                    self.open_child(level, index, true);
                    Outcome::Changed
                }
                _ => Outcome::Next,
            },
            Key::Left => {
                if level > 0 {
                    self.levels.pop();
                    Outcome::Changed
                } else {
                    Outcome::Previous
                }
            }
            Key::Escape => {
                if level > 0 {
                    self.levels.pop();
                    Outcome::Changed
                } else {
                    Outcome::Dismiss
                }
            }
            Key::Enter => match self.levels[level].hot {
                Some(index) => self.activate(level, index),
                None => Outcome::None,
            },
            Key::Char(ch) => self.mnemonic(ch.to_ascii_lowercase()),
            _ => Outcome::None,
        }
    }

    /// A typed letter chooses the item with that mnemonic; without one, it
    /// cycles through items starting with that letter.
    fn mnemonic(&mut self, ch: char) -> Outcome {
        let level = self.levels.len() - 1;
        let items = &self.levels[level].items;
        let explicit: Vec<usize> = (0..items.len())
            .filter(|&i| items[i].enabled && items[i].mnemonic() == Some(ch))
            .collect();
        if explicit.len() == 1 {
            return self.activate(level, explicit[0]);
        }
        let candidates: Vec<usize> = if explicit.is_empty() {
            (0..items.len())
                .filter(|&i| items[i].selectable() && items[i].first_letter() == Some(ch))
                .collect()
        } else {
            explicit
        };
        match candidates.len() {
            0 => Outcome::None,
            1 => self.activate(level, candidates[0]),
            _ => {
                let current = self.levels[level].hot;
                let next = candidates
                    .iter()
                    .copied()
                    .find(|&i| current.map_or(true, |c| i > c))
                    .unwrap_or(candidates[0]);
                self.levels[level].hot = Some(next);
                self.levels.truncate(level + 1);
                Outcome::Changed
            }
        }
    }
}

/// Draw every open level of a menu.
pub fn paint(p: &mut Painter<'_>, menu: &Menu) {
    for (index, level) in menu.levels.iter().enumerate() {
        paint_level(p, level);
        if index == 0 {
            if let Some(rect) = menu.search_rect() {
                paint_search(p, rect, &menu.search, level.scale);
            }
        }
    }
}

/// The search field: a magnifier, then what is typed (or a hint) and the
/// caret, at the menu's scale.
fn paint_search(p: &mut Painter<'_>, rect: Rect, query: &str, s: Scale) {
    theme::rounded_box(p, rect, s.px(4), theme::well(), theme::accent());
    // Magnifier: a ring and a handle (its 100 % drawing, each pixel a
    // square of the scale's).
    let (cx, cy) = (rect.left + s.px(15), rect.top + rect.height() / 2 - s.px(1));
    let dot = |p: &mut Painter<'_>, dx: i32, dy: i32| {
        p.fill(Rect::new(cx + s.px(dx), cy + s.px(dy), cx + s.px(dx + 1), cy + s.px(dy + 1)), theme::text_dim());
    };
    for dy in -5..=5i32 {
        for dx in -5..=5i32 {
            let d = dx * dx + dy * dy;
            if (13..=24).contains(&d) {
                dot(p, dx, dy);
            }
        }
    }
    for i in 0..4 {
        dot(p, 4 + i, 4 + i);
        dot(p, 5 + i, 4 + i);
    }
    let size = s.text(13);
    let x = rect.left + s.px(30);
    let y = rect.top + (rect.height() - size) / 2;
    let caret_bottom = y + s.px(14);
    if query.is_empty() {
        p.utext_sized(x, y, "Type to search", theme::text_dim(), false, size);
        p.vline(x - 1, y - 1, caret_bottom, theme::text());
    } else {
        let w = |t: &str| glyphs::width_sized(t, false, size);
        let shown = glyphs::fit_by(query, rect.width() - s.px(40), w);
        p.utext_sized(x, y, &shown, theme::text(), false, size);
        let caret = x + w(&shown).min(w(query));
        p.vline(caret + 1, y - 1, caret_bottom, theme::text());
    }
}

fn paint_level(p: &mut Painter<'_>, level: &Level) {
    let full = level.rect;
    let s = level.scale;
    let size = s.text(13);
    let face = crate::win32::gfx::pick_face(size, false);
    let radius = s.px(if level.style == Style::Start { 6 } else { 4 });
    theme::rounded_box(p, full, radius, theme::surface(), theme::border());
    // The icons: the 32-pixel bitmap where the 16-pixel one would be
    // stretched (the menu's items were made with it, `Scale::icon_source`).
    let icon_size = s.px(16);
    for (index, item) in level.items.iter().enumerate() {
        let row = level.screen_row(index);
        if matches!(item.kind, Kind::Separator) {
            let y = row.top + row.height() / 2;
            p.hline(row.left + s.px(6), row.right - s.px(6), y, theme::border());
            continue;
        }
        let hot = level.hot == Some(index);
        if hot {
            theme::rounded(p, row, s.px(3), theme::menu_hot());
            if level.style == Style::Start {
                // The match Enter starts: an accent mark at its left.
                p.fill(
                    Rect::new(row.left + s.px(1), row.top + s.px(7), row.left + s.px(3), row.bottom - s.px(7)),
                    theme::accent(),
                );
            }
        }
        let color = if item.enabled {
            theme::text()
        } else {
            theme::text_disabled()
        };
        let icon_x = match level.style {
            Style::Start => row.left + s.px(12),
            _ => row.left + s.px(6),
        };
        if let Some(icon) = &item.icon {
            let icon_y = row.top + (row.height() - icon_size) / 2;
            icons::draw(p, icon, icon_x, icon_y, icon_size, false);
            if item.overlay {
                icons::draw_shortcut_overlay(p, icon_x, icon_y, icon_size);
            }
        }
        let text_x = full.left + s.px(label_x(level.style));
        let text_y = row.top + (row.height() - size) / 2;
        let label = &item.label;
        if item.default && item.enabled {
            // Default items (the double-click action) are bold.
            p.utext_sized(text_x, text_y, &glyphs::plain(label), color, true, size);
        } else if level.style == Style::Start {
            // Typing searches here, so letters are not shortcuts: no
            // underlines.
            p.utext_in(face, text_x, text_y, &glyphs::plain(label), color);
        } else {
            p.umnemonic_in(face, text_x, text_y, label, color);
        }
        if !item.accel.is_empty() {
            p.utext_in(
                face,
                full.left + level.accel_x,
                text_y,
                &item.accel,
                if item.enabled {
                    theme::text_dim()
                } else {
                    theme::text_disabled()
                },
            );
        }
        if matches!(item.kind, Kind::Submenu(_)) {
            theme::chevron(p, row.right - s.px(10), row.top + row.height() / 2, 3, color);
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
    use crate::shell::Key;

    fn sample() -> Menu {
        let items = vec![
            Item::submenu(
                "&Programs",
                vec![
                    Item::submenu("Accessories", vec![Item::command("Notepad", Command::Run)]),
                    Item::command("Explorer", Command::Up),
                ],
            ),
            Item::submenu("&Documents", vec![]),
            Item::separator(),
            Item::command("&Run...", Command::Run),
            Item::command("Sh&ut Down...", Command::ShutDown),
        ];
        Menu::open(items, Style::Start, Anchor::Above(2, 672), (1024, 700))
    }

    #[test]
    fn start_menu_sits_above_the_taskbar() {
        let menu = sample();
        assert_eq!(menu.levels[0].rect.bottom, 672);
        assert_eq!(menu.levels[0].rect.left, 2);
        assert_eq!(menu.rect().width(), START_WIDTH);
        // The search field is at the top, above the first row.
        let search = menu.search_rect().unwrap();
        let programs = menu.item_rect("Programs").unwrap();
        assert!(search.bottom <= programs.top);
        assert!(menu.rect().contains(search.left, search.top));
    }

    /// Draws `menu` on a surface of `screen` and gives the pixels that
    /// differ from the background.
    fn drawn(menu: &Menu, screen: (i32, i32)) -> Vec<(i32, i32)> {
        let mut surface = crate::win32::gfx::Surface::new(screen.0, screen.1, 24);
        let blank = surface.get(0, 0);
        let mut p = Painter { clip: crate::win32::gfx::Region::from_rect(Rect::sized(0, 0, screen.0, screen.1)), surface: &mut surface, ox: 0, oy: 0, mirror: None };
        paint(&mut p, menu);
        (0..screen.1).flat_map(|y| (0..screen.0).map(move |x| (x, y))).filter(|&(x, y)| surface.get(x, y) != blank).collect()
    }

    #[test]
    fn menus_at_the_shells_scale_are_laid_out_drawn_and_clicked_alike() {
        let screen = (1920, 1080);
        for (percent, dpi) in [(125, 120), (150, 144)] {
            let s = Scale::from_dpi(Some(dpi));
            let items = || vec![
                Item::submenu("&Programs", vec![Item::command("Notepad", Command::Run)]),
                Item::separator(),
                Item::command("&Run...", Command::Run).accel("Win+R"),
                Item::command("Sh&ut Down...", Command::ShutDown),
            ];
            let mut start = Menu::open_scaled(items(), Style::Start, Anchor::Above(5, 1000), screen, s);
            assert_eq!(start.scale(), s);
            assert_eq!(start.rect().width(), START_WIDTH * percent / 100, "the Menu's width at {percent} %");
            assert_eq!(start.rect().bottom, 1000);
            let search = start.search_rect().unwrap();
            assert_eq!(search.height(), s.px(SEARCH_HEADER - 6) - s.px(10));
            let run = start.item_rect("Run...").unwrap();
            assert_eq!(run.height(), crate::win32::dpi::scale(28, dpi), "a row of the Menu");
            assert!(search.bottom <= start.item_rect("Programs").unwrap().top);
            // A click on the row's last pixel chooses it.
            assert_eq!(start.click(run.right - 1, run.bottom - 1), Outcome::Chosen(Command::Run));
            // Its submenu opens at the same scale, beside it, on the screen.
            start.hover(run.left + 1, start.item_rect("Programs").unwrap().top + 1);
            let notepad = start.item_rect("Notepad").unwrap();
            assert_eq!(notepad.height(), crate::win32::dpi::scale(22, dpi));
            assert!(notepad.left >= start.rect().right - s.px(2) && notepad.right <= screen.0);
            // What is drawn is inside the menu's levels.
            let pixels = drawn(&start, screen);
            assert!(!pixels.is_empty());
            assert!(pixels.iter().all(|&(x, y)| start.contains(x, y)), "drawn outside its levels at {percent} %");
            // A context menu near the screen's corner stays on it.
            let context = Menu::open_scaled(items(), Style::Icons, Anchor::Point(1915, 1075), screen, s);
            let r = context.rect();
            assert!(r.left >= 0 && r.top >= 0 && r.right <= screen.0 && r.bottom <= screen.1);
            assert_eq!(context.item_rect("Run...").unwrap().height(), crate::win32::dpi::scale(22, dpi));
        }
        // 100 %: as before.
        let menu = Menu::open_scaled(vec![Item::command("&Run...", Command::Run)], Style::Plain, Anchor::Point(10, 10), screen, Scale::NORMAL);
        assert_eq!(menu.item_rect("Run...").unwrap(), Menu::open(vec![Item::command("&Run...", Command::Run)], Style::Plain, Anchor::Point(10, 10), screen).item_rect("Run...").unwrap());
        assert_eq!(menu.item_rect("Run...").unwrap().height(), 20);
    }

    #[test]
    fn other_menus_have_no_search_field() {
        let menu = Menu::open(
            vec![Item::command("&Open", Command::OpenSelection)],
            Style::Icons,
            Anchor::Point(10, 10),
            (1024, 700),
        );
        assert!(menu.search_rect().is_none());
    }

    #[test]
    fn plain_labels_drop_mnemonic_marks() {
        assert_eq!(glyphs::plain("Sh&ut Down..."), "Shut Down...");
        assert_eq!(glyphs::plain("Tom && Jerry"), "Tom & Jerry");
        assert_eq!(glyphs::plain("&"), "");
    }

    #[test]
    fn highlight_first_skips_disabled_items_and_closes_submenus() {
        let mut menu = Menu::open(
            vec![
                Item::empty(),
                Item::submenu("&Programs", vec![Item::command("Notepad", Command::Run)]),
                Item::command("&Run...", Command::Run),
            ],
            Style::Start,
            Anchor::Above(2, 672),
            (1024, 700),
        );
        menu.key(Key::Down);
        menu.key(Key::Down);
        menu.key(Key::Right);
        assert_eq!(menu.depth(), 2);
        menu.highlight_first();
        assert_eq!(menu.depth(), 1);
        assert_eq!(menu.hot_label(), Some("&Programs"));
        assert_eq!(menu.labels(), vec!["(Empty)", "&Programs", "&Run..."]);
    }

    #[test]
    fn hovering_cascades_submenus_and_clicking_chooses() {
        let mut menu = sample();
        let programs = menu.item_rect("Programs").unwrap();
        assert_eq!(
            menu.hover(programs.left + 5, programs.top + 5),
            Outcome::Changed
        );
        assert_eq!(menu.depth(), 2);
        let accessories = menu.item_rect("Accessories").unwrap();
        assert!(accessories.left >= programs.right - 3);
        menu.hover(accessories.left + 5, accessories.top + 5);
        assert_eq!(menu.depth(), 3);
        let notepad = menu.item_rect("Notepad").unwrap();
        assert_eq!(
            menu.click(notepad.left + 5, notepad.top + 5),
            Outcome::Chosen(Command::Run)
        );
        // An empty submenu shows a disabled placeholder.
        let documents = menu.item_rect("Documents").unwrap();
        menu.hover(documents.left + 5, documents.top + 5);
        assert!(menu.item_rect("(Empty)").is_some());
        assert_eq!(menu.click(5, 5), Outcome::Dismiss);
    }

    #[test]
    fn keyboard_navigation_and_mnemonics() {
        let mut menu = sample();
        assert_eq!(menu.key(Key::Down), Outcome::Changed);
        assert_eq!(menu.hot_label(), Some("&Programs"));
        assert_eq!(menu.key(Key::Up), Outcome::Changed);
        assert_eq!(menu.hot_label(), Some("Sh&ut Down..."));
        assert_eq!(menu.key(Key::Char('p')), Outcome::Changed);
        assert_eq!(menu.depth(), 2);
        assert_eq!(menu.hot_label(), Some("Accessories"));
        menu.key(Key::Right);
        assert_eq!(menu.hot_label(), Some("Notepad"));
        assert_eq!(menu.key(Key::Enter), Outcome::Chosen(Command::Run));
        menu.key(Key::Left);
        menu.key(Key::Escape);
        assert_eq!(menu.depth(), 1);
        assert_eq!(menu.key(Key::Char('u')), Outcome::Chosen(Command::ShutDown));
        assert_eq!(menu.key(Key::Escape), Outcome::Dismiss);
    }
}
