//! The Menu (#1797), in the manner of current desktop systems: a search
//! box at the top (typing anywhere searches, as the old Menu did, with
//! its matches, its "Run ..." and the shell's own commands), the
//! user's pinned programs as a grid of square tiles (icon above name),
//! every program as an alphabetical list behind "All programs", and
//! along the bottom the user (Lock, Log off), Documents and power (Sleep,
//! Restart, Shut down). It opens above the Menu button, centred over it
//! (`layout`); everything is drawn at the taskbar's scale.
//!
//! Keys: arrows move through the grid and the lists, Tab goes from part
//! to part, Enter starts (Ctrl+Shift+Enter as administrator), the menu
//! key (or Shift+F10) offers pin and unpin, Esc closes. What the old
//! Menu had: Programs is "All programs"; Documents, the button in the
//! band; Help, Run..., Terminal, Settings and Task Manager are pinned
//! tiles (and in the list); Lock and Log off under the user; Sleep,
//! Restart and Shut down under power.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod layout;
pub mod state;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

use super::dock::{self, pins, Pin};
use super::icon_art::{self, Art, Picture};
use super::*;
use state::{Entry, Hot, Panel, View};

/// A search box's hint while nothing is typed.
const HINT: &str = "Type to search programs and settings";

impl Shell {
    // ── Opening and closing ──────────────────────────────────────────────

    pub fn grid_open(&self) -> bool {
        self.grid.is_some()
    }

    pub(super) fn open_grid(&mut self) {
        self.commit_rename();
        self.quick = None;
        self.close_overflow();
        self.tray_focus = None;
        self.menu = None;
        self.dock.focus = None;
        // (Its search finds shortcuts put in the Start Menu meanwhile, #1820.)
        self.search_index_check();
        let layout = self.grid_layout();
        self.grid = Some(Panel::new(layout, self.grid_tiles(), state::rows(self.grid_all())));
    }

    pub(super) fn close_grid(&mut self) {
        self.grid = None;
        if self.menu.as_ref().is_some_and(|m| m.owner == MenuOwner::Grid) {
            self.menu = None;
        }
    }

    /// The Menu goes when something else took the screen or the
    /// keyboard after a key or a press: a dialog, the launcher, clipboard
    /// history, a panel or the hidden icons of the notification area, the
    /// notification centre, a log-on, power or elevation screen, the
    /// screenshot overlay, Alt+Tab.
    pub(super) fn grid_settle(&mut self) {
        let taken = self.dialog.is_some()
            || self.launcher_open()
            || self.clip_open()
            || self.quick.is_some()
            || self.overflow_open()
            || self.notify.centre.is_some()
            || self.login.is_some()
            || self.power.is_some()
            || self.elevation.is_some()
            || self.capture_has_keyboard()
            || self.switcher_open();
        if self.grid.is_some() && taken {
            self.close_grid();
        }
    }

    pub(super) fn toggle_grid(&mut self) {
        if self.grid.is_some() {
            self.close_grid();
        } else {
            self.open_grid();
        }
    }

    /// The pins changed: the tiles again (the view, what is typed and the
    /// highlight stay).
    pub(super) fn refresh_grid(&mut self) {
        if self.grid.is_none() {
            return;
        }
        let tiles = self.grid_tiles();
        if let Some(panel) = self.grid.as_mut() {
            if let Hot::Tile(i) = panel.hot {
                panel.hot = if tiles.is_empty() { Hot::Search } else { Hot::Tile(i.min(tiles.len() - 1)) };
            }
            panel.tiles = tiles;
            panel.fit();
        }
    }

    /// Where the Menu goes: over the Menu button.
    fn grid_layout(&self) -> layout::Layout {
        let button = self.start_rect();
        let s = self.bar_scale();
        layout::Layout::new(button.left + button.width() / 2, self.screen.1 - taskbar_height() - s.px(12), self.screen.0, s)
    }

    // ── What it lists ────────────────────────────────────────────────────

    /// An entry for a file of the Start Menu, the desktop or a pin: a
    /// shortcut known by the program it starts.
    fn grid_file_entry(&self, path: &VolPath, name: Option<&str>) -> Entry {
        let file = path.last().map(String::as_str).unwrap_or("");
        let name = name.map(str::to_owned).unwrap_or_else(|| if matches!(extension(file).as_str(), "LNK" | "EXE") { stem(file).to_string() } else { file.to_owned() });
        let guest = |p: &VolPath| self.volume.as_ref().map(|v| v.guest_path(p)).unwrap_or_else(|| format!("C:{}", path_text(p)));
        let target = match extension(file).as_str() {
            "LNK" => self.resolve_link(path).map(|(t, _)| guest(&t)).unwrap_or_else(|| guest(path)),
            _ => guest(path),
        };
        Entry {
            pin: Pin::program(&target, &guest(path), &name),
            name,
            command: Command::Open(path.clone()),
            file: Some(path.clone()),
            builtin: None,
            program: self.starts_program(path),
        }
    }

    fn grid_pin_entry(&self, pin: &Pin) -> Option<Entry> {
        let command = match pin.key.as_str() {
            pins::EXPLORER => Command::Explore(Vec::new()),
            pins::SETTINGS => Command::Settings(None),
            pins::TERMINAL => Command::Open(terminal_path()),
            pins::TASK_MANAGER => Command::TaskManager,
            pins::RUN => Command::Run,
            pins::HELP => Command::About,
            _ => {
                let path = volume::from_guest(&pin.launch);
                let mut entry = self.grid_file_entry(&path, Some(&pin.name).filter(|n| !n.is_empty()).map(String::as_str));
                entry.pin = pin.clone();
                return Some(entry);
            }
        };
        if pin.key == pins::EXPLORER && self.volume.is_none() {
            return None;
        }
        Some(Entry { name: pin.name.clone(), pin: pin.clone(), command, file: None, builtin: pin.builtin_icon(), program: false })
    }

    fn grid_pins(&self) -> Vec<Pin> {
        pins::load(&self.user_key(), pins::Place::Menu, self.app_center_installed())
    }

    /// The pinned tiles.
    fn grid_tiles(&self) -> Vec<Entry> {
        self.grid_pins().iter().filter_map(|p| self.grid_pin_entry(p)).collect()
    }

    /// Every program: the shell's own, the Start Menu's (the user's and
    /// everyone's, from every folder), the desktop's; each once (a
    /// shortcut and its program are one), by name.
    fn grid_all(&self) -> Vec<Entry> {
        let mut out: Vec<Entry> = pins::BUILTINS.iter().filter_map(|(key, ..)| Pin::builtin(key).and_then(|p| self.grid_pin_entry(&p))).collect();
        let mut files: Vec<VolPath> = Vec::new();
        if let Some(volume) = &self.volume {
            let mut pending: Vec<(VolPath, usize)> = self.places.programs.iter().map(|dir| (dir.clone(), 0)).collect();
            while let Some((dir, depth)) = pending.pop() {
                for entry in volume.list(&dir).unwrap_or_default() {
                    let path = join(&dir, &entry.name);
                    if entry.is_dir {
                        if depth < 6 {
                            pending.push((path, depth + 1));
                        }
                    } else if matches!(extension(&entry.name).as_str(), "LNK" | "EXE") {
                        files.push(path);
                    }
                }
            }
        }
        files.extend(self.programs.iter().map(|(_, path)| path.clone()));
        files.extend(self.icons.iter().filter_map(|icon| match &icon.target {
            Target::Path(path) if !icon.is_dir && self.starts_program(path) => Some(path.clone()),
            _ => None,
        }));
        for path in files {
            let entry = self.grid_file_entry(&path, None);
            if !out.iter().any(|e| e.pin.key == entry.pin.key) {
                out.push(entry);
            }
        }
        out.sort_by_cached_key(|e| crate::win32::collate::sort_key(&e.name));
        out
    }

    // ── Doing ────────────────────────────────────────────────────────────

    /// Start what is highlighted (Enter, a click).
    fn grid_choose(&mut self, hot: Hot) {
        let Some(panel) = self.grid.as_mut() else { return };
        let command = match (panel.view, hot) {
            (_, Hot::Search) => match panel.view {
                View::Search => (0..panel.results.len()).find(|&n| panel.selectable(n)).and_then(|n| panel.result_command(n)),
                _ => None,
            },
            (View::Search, Hot::Row(n)) => panel.result_command(n),
            (_, Hot::Tile(_) | Hot::Row(_)) => panel.entry(hot).map(|e| e.command.clone()),
            (_, Hot::Switch) => {
                let all = panel.view != View::All;
                panel.show_all(all);
                panel.hot = Hot::Switch;
                return;
            }
            (_, Hot::User) => return self.grid_user_menu(),
            (_, Hot::Power) => return self.grid_power_menu(),
            (_, Hot::Documents) => Some(Command::Explore(self.places.documents.clone())),
        };
        if let Some(command) = command {
            self.close_grid();
            self.execute(command, Place::Desktop);
        }
    }

    /// Ctrl+Shift+Enter: what is highlighted, as administrator.
    fn grid_choose_as_admin(&mut self) -> bool {
        let Some(panel) = self.grid.as_ref() else { return false };
        let hot = if panel.hot == Hot::Search && panel.view == View::Search { (0..panel.results.len()).find(|&n| panel.selectable(n)).map(Hot::Row).unwrap_or(Hot::Search) } else { panel.hot };
        let command = match (panel.view, hot) {
            (View::Search, Hot::Row(n)) => panel.result_command(n),
            _ => panel.entry(hot).map(|e| e.command.clone()),
        };
        match command {
            Some(Command::Open(path)) => {
                self.close_grid();
                self.run_as_admin(path);
                true
            }
            Some(Command::RunText(text)) => {
                self.close_grid();
                self.run_command(&text, true);
                true
            }
            _ => false,
        }
    }

    /// A menu of the Menu's (over it: it stays open).
    fn grid_popup(&mut self, items: Vec<Item>, anchor: Anchor, keyboard: bool) {
        let s = self.bar_scale();
        let mut menu = Menu::open_scaled(items, Style::Icons, anchor, self.screen, s);
        if keyboard {
            menu.key(Key::Down);
        }
        self.menu = Some(OpenMenu { menu, owner: MenuOwner::Grid });
    }

    /// The user's menu: Lock, Log off, their account.
    fn grid_user_menu(&mut self) {
        let Some(user) = self.user.clone() else { return };
        let mut items = vec![
            Item::command("Lock", Command::Lock).icon(icons::builtin(Builtin::Shield), false),
            Item::command(&format!("Log Off {}...", user.user.name.replace('&', "&&")), Command::LogOff).icon(icons::builtin(Builtin::Run), false),
        ];
        if self.accounts.is_some() {
            items.push(Item::command("Your account", Command::Settings(Some(settings::Section::Account))).icon(icons::builtin(Builtin::User), false));
        }
        let (rect, keyboard) = self.grid.as_ref().map(|p| (p.layout.user, p.keyboard)).unwrap_or_default();
        self.grid_popup(items, Anchor::Above(rect.left, rect.top - self.bar_scale().px(4)), keyboard);
    }

    /// Power: Sleep (where the machine can), Restart, Shut down.
    fn grid_power_menu(&mut self) {
        let restart = match &self.updates.staged {
            Some(version) => format!("Restart and install OTW {version}..."),
            None => String::from("Restart..."),
        };
        let mut items = Vec::new();
        if self.can_sleep {
            items.push(Item::command("Sleep", Command::Sleep).icon(icons::builtin(Builtin::Moon), false));
        }
        items.push(Item::command(&restart, Command::Restart).icon(icons::builtin(Builtin::Update), false));
        items.push(Item::command("Shut Down...", Command::ShutDown).icon(icons::builtin(Builtin::ShutDown), false));
        let (rect, keyboard) = self.grid.as_ref().map(|p| (p.layout.power, p.keyboard)).unwrap_or_default();
        let s = self.bar_scale();
        let width = Menu::open_scaled(items.clone(), Style::Icons, Anchor::Above(0, 0), self.screen, s).rect().width();
        self.grid_popup(items, Anchor::Above(rect.right - width, rect.top - s.px(4)), keyboard);
    }

    /// The menu of a program in the grid or the list: open, as
    /// administrator, pin or unpin (to the Menu, to the taskbar).
    fn grid_context(&mut self, hot: Hot, at: Option<(i32, i32)>) {
        let Some(panel) = self.grid.as_ref() else { return };
        let keyboard = at.is_none();
        let entry = match (panel.view, hot) {
            (View::Search, Hot::Row(n)) => match panel.result_command(n) {
                Some(Command::Open(path)) => Some(self.grid_file_entry(&path, Some(&panel.results[n].label.replace("&&", "&")))),
                _ => None,
            },
            _ => panel.entry(hot).cloned(),
        };
        let Some(entry) = entry else { return };
        let rect = panel.tile_rect(match hot { Hot::Tile(i) => i, _ => usize::MAX }).or_else(|| match hot { Hot::Row(n) => panel.row_rect(n), _ => None }).unwrap_or_default();
        let (x, y) = at.unwrap_or((rect.left + rect.width() / 2, rect.top + rect.height() / 2));
        let in_menu = self.grid_pins().iter().any(|p| p.key == entry.pin.key);
        let on_taskbar = self.taskbar_pins().iter().any(|p| p.key == entry.pin.key);
        let mut items = vec![Item::command("Open", entry.command.clone()).default_item()];
        if let (true, Some(file)) = (entry.program, &entry.file) {
            items.push(Item::command("Run as administrator", Command::RunAsAdmin(file.clone())).icon(icons::builtin(Builtin::Shield), false));
        }
        items.push(Item::separator());
        items.push(Item::command(if in_menu { "Unpin from Menu" } else { "Pin to Menu" }, Command::Dock(dock::Action::Pin(pins::Place::Menu, entry.pin.clone(), !in_menu))));
        items.push(Item::command(if on_taskbar { "Unpin from taskbar" } else { "Pin to taskbar" }, Command::Dock(dock::Action::Pin(pins::Place::Taskbar, entry.pin.clone(), !on_taskbar))));
        self.grid_popup(items, Anchor::Point(x, y), keyboard);
    }

    // ── Input ────────────────────────────────────────────────────────────

    /// A key while the Menu is open (and no menu of its is over it).
    pub(super) fn grid_key(&mut self, key: Key, mods: Mods) -> bool {
        if key == Key::Enter && mods.ctrl && mods.shift && self.grid_choose_as_admin() {
            return true;
        }
        let Some(panel) = self.grid.as_mut() else { return false };
        match key {
            Key::Escape => {
                self.close_grid();
                return true;
            }
            Key::Char(ch) if !mods.ctrl && !mods.alt => {
                panel.query.push(ch);
                return self.grid_search();
            }
            Key::Backspace => {
                if panel.query.pop().is_some() {
                    return self.grid_search();
                }
                return true;
            }
            Key::Apps => {
                let hot = panel.hot;
                self.grid_context(hot, None);
                return true;
            }
            Key::F10 if mods.shift => {
                let hot = panel.hot;
                self.grid_context(hot, None);
                return true;
            }
            Key::Enter => {
                let hot = panel.hot;
                self.grid_choose(hot);
                return true;
            }
            _ => {}
        }
        panel.navigate(key, mods.shift);
        true
    }

    /// What is typed changed: the matches again.
    fn grid_search(&mut self) -> bool {
        let query = self.grid.as_ref().map(|p| p.query.clone()).unwrap_or_default();
        let results = if query.trim().is_empty() { Vec::new() } else { self.search_items(&query) };
        if let Some(panel) = self.grid.as_mut() {
            panel.set_results(results);
            // (The best match is lit, without the ring the arrows give.)
            panel.keyboard = false;
        }
        true
    }

    fn grid_switch_width(&self) -> i32 {
        let s = self.bar_scale();
        let label = self.grid.as_ref().and_then(Panel::switch_label).unwrap_or("");
        panel::width(label, false, panel::TEXT, s) + s.px(12)
    }

    /// A press while the Menu is open: inside it handled; outside it
    /// closes it (and the press goes on, but for the Menu button's, which
    /// only closes it).
    pub(super) fn grid_down(&mut self, x: i32, y: i32, button: Button) -> Option<PointerOutcome> {
        let panel = self.grid.as_ref()?;
        if !panel.layout.rect.contains(x, y) {
            self.close_grid();
            return self.start_rect().contains(x, y).then_some(PointerOutcome::Handled);
        }
        let width = self.grid_switch_width();
        let hit = panel.hit(x, y, width);
        if let (Some(hot), Some(panel)) = (hit, self.grid.as_mut()) {
            panel.hot = hot;
            panel.keyboard = false;
            match button {
                Button::Left => self.grid_choose(hot),
                Button::Right => self.grid_context(hot, Some((x, y))),
            }
        }
        Some(PointerOutcome::Handled)
    }

    /// The pointer moved: what is under it is highlighted.
    pub(super) fn grid_move(&mut self, x: i32, y: i32) -> bool {
        let width = self.grid_switch_width();
        let Some(panel) = self.grid.as_mut() else { return false };
        match panel.hit(x, y, width).filter(|h| *h != Hot::Search) {
            Some(hot) if hot != panel.hot || panel.keyboard => {
                panel.hot = hot;
                panel.keyboard = false;
                true
            }
            _ => false,
        }
    }

    pub(super) fn grid_wheel(&mut self, x: i32, y: i32, lines: i32) -> bool {
        let Some(panel) = self.grid.as_mut() else { return false };
        if !panel.layout.rect.contains(x, y) {
            return false;
        }
        panel.wheel(lines);
        true
    }

    // ── For tests and scripted input ─────────────────────────────────────

    /// What is highlighted in the Menu.
    pub fn grid_hot_label(&self) -> Option<String> {
        self.grid.as_ref()?.hot_label()
    }

    /// The names the Menu lists in its view.
    pub fn grid_labels(&self) -> Vec<String> {
        self.grid.as_ref().map(Panel::labels).unwrap_or_default()
    }

    /// Where a tile, a row, the switch or a part of the band labelled
    /// `label` is.
    pub(super) fn grid_item_rect(&self, label: &str) -> Option<Rect> {
        let panel = self.grid.as_ref()?;
        if panel.switch_label() == Some(label) {
            return Some(panel.layout.switch(self.grid_switch_width()));
        }
        match label {
            "Power" => return Some(panel.layout.power),
            "Documents" => return Some(panel.layout.documents),
            _ => {}
        }
        if self.user.as_ref().is_some_and(|u| u.user.name == label) {
            return Some(panel.layout.user);
        }
        match panel.view {
            View::Pinned => panel.tiles.iter().position(|e| e.name == label).and_then(|i| panel.tile_rect(i)),
            View::All => panel.all.iter().position(|r| matches!(r, state::Row::Entry(e) if e.name == label)).and_then(|n| panel.row_rect(n)),
            View::Search => panel.results.iter().position(|i| i.label.replace('&', "") == label).and_then(|n| panel.row_rect(n)),
        }
    }

    // ── Painting ─────────────────────────────────────────────────────────

    /// The icon of an entry, its bitmap `source` pixels
    /// (`Scale::icon_source`).
    fn grid_icon(&self, entry: &Entry, source: i32) -> (Picture, bool) {
        if let Some(art) = entry.pin.art() {
            return (Picture::Art(art), false);
        }
        match (&entry.file, entry.builtin) {
            (Some(file), _) => {
                let (bitmap, overlay) = self.icon_for(file, false, source, 0);
                (Picture::of_bitmap(bitmap), overlay)
            }
            (None, Some(builtin)) => (Art::of(builtin).map_or_else(|| Picture::Bitmap(icons::builtin(builtin)), Picture::Art), false),
            (None, None) => (Picture::Art(Art::Program), false),
        }
    }

    pub(super) fn paint_grid(&self, p: &mut Painter<'_>) {
        let Some(panel) = self.grid.as_ref() else { return };
        let l = &panel.layout;
        let s = l.scale;
        theme::rounded_box(p, l.rect, s.px(8), theme::surface(), theme::border());
        self.paint_grid_search(p, panel);
        // The title and its switch.
        let title = match panel.view {
            View::Pinned => "Pinned",
            View::All => "All programs",
            View::Search => "Best matches",
        };
        panel::text_in(p, l.header, l.header.left, title, theme::text(), true, s);
        if let Some(label) = panel.switch_label() {
            let rect = l.switch(self.grid_switch_width());
            let hot = panel.hot == Hot::Switch;
            theme::rounded_box(p, rect, s.px(4), if hot { theme::menu_hot() } else { theme::raised() }, theme::border());
            let text_w = panel::width(label, false, panel::TEXT, s);
            let arrow = Rect::sized(0, rect.top, s.px(12), rect.height());
            if panel.view == View::All {
                let left = rect.left + (rect.width() - text_w - s.px(12)) / 2;
                panel::chevron(p, Rect { left, right: left + s.px(8), ..arrow }, panel::Point::Left, theme::text(), s);
                panel::text_in(p, rect, left + s.px(12), label, theme::text(), false, s);
            } else {
                let left = rect.left + (rect.width() - text_w - s.px(12)) / 2;
                panel::text_in(p, rect, left, label, theme::text(), false, s);
                let x = left + text_w + s.px(4);
                panel::chevron(p, Rect { left: x, right: x + s.px(8), ..arrow }, panel::Point::Right, theme::text(), s);
            }
            if hot && panel.keyboard {
                panel::ring(p, rect, s);
            }
        }
        match panel.view {
            View::Pinned => self.paint_grid_tiles(p, panel),
            _ => self.paint_grid_list(p, panel),
        }
        self.paint_grid_footer(p, panel);
    }

    fn paint_grid_search(&self, p: &mut Painter<'_>, panel: &Panel) {
        let l = &panel.layout;
        let s = l.scale;
        let rect = l.search;
        let focused = matches!(panel.hot, Hot::Search) || panel.view == View::Search;
        theme::rounded_box(p, rect, s.px(8), theme::well(), if focused { theme::accent() } else { theme::border() });
        // A magnifier: a ring and its handle.
        let r = s.px(5);
        let (cx, cy) = (rect.left + s.px(18), rect.top + rect.height() / 2 - s.px(1));
        let thick = (s.0 / 100).max(1);
        for dy in -r - thick..=r + thick {
            for dx in -r - thick..=r + thick {
                let d = ((dx * dx + dy * dy) as f32).sqrt();
                if d >= (r - thick) as f32 + 0.5 && d <= r as f32 + 0.5 {
                    p.pixel(cx + dx, cy + dy, theme::text_dim());
                }
            }
        }
        for i in 0..s.px(4) {
            for t in 0..thick + 1 {
                p.pixel(cx + r - 1 + i + t, cy + r - 1 + i, theme::text_dim());
            }
        }
        let x = rect.left + s.px(36);
        let size = s.text(panel::TEXT);
        let y = rect.top + (rect.height() - size) / 2;
        let room = rect.right - s.px(12) - x;
        let (text, colour) = if panel.query.is_empty() { (HINT.to_owned(), theme::text_dim()) } else { (panel::fit(&panel.query, room, false, panel::TEXT, s), theme::text()) };
        let caret_x = if panel.query.is_empty() { x } else { x + panel::width(&text, false, panel::TEXT, s) + s.px(1) };
        p.utext_sized(x, y, &text, colour, false, size);
        p.fill(Rect::sized(caret_x - 1, y - s.px(1), thick, size + s.px(2)), theme::text());
    }

    fn paint_grid_tiles(&self, p: &mut Painter<'_>, panel: &Panel) {
        let l = &panel.layout;
        let s = l.scale;
        if panel.tiles.is_empty() {
            let note = "Nothing is pinned. Pin programs from All programs with the right button.";
            for (n, line) in panel::wrap(note, l.body.width() - s.px(32), panel::TEXT, s).iter().enumerate() {
                panel::text(p, l.body.left + s.px(16), l.body.top + s.px(16) + n as i32 * s.px(18), line, theme::text_dim(), false, panel::TEXT, s);
            }
            return;
        }
        let icon = s.px(32);
        for (i, entry) in panel.tiles.iter().enumerate() {
            let Some(rect) = panel.tile_rect(i) else { continue };
            let cell = layout::tile_cell(rect, s);
            let hot = panel.hot == Hot::Tile(i);
            if hot {
                theme::rounded(p, cell, s.px(6), theme::menu_hot());
            }
            let (picture, overlay) = self.grid_icon(entry, s.icon_source(32));
            let (ix, iy) = (cell.left + (cell.width() - icon) / 2, cell.top + s.px(layout::TILE_TOP));
            picture.draw(p, ix, iy, icon);
            if overlay {
                icons::draw_shortcut_overlay(p, ix, iy, icon);
            }
            // Its name under it in two lines at most, the second cut.
            let line_h = s.px(layout::NAME_LINE);
            for (n, line) in layout::tile_name(&entry.name, cell.width() - s.px(8), s).iter().enumerate() {
                let w = panel::width(line, false, panel::TEXT, s);
                panel::text(p, cell.left + (cell.width() - w) / 2, iy + icon + s.px(layout::NAME_GAP) + n as i32 * line_h, line, theme::text(), false, panel::TEXT, s);
            }
            if hot && panel.keyboard {
                panel::ring(p, cell, s);
            }
        }
        // More rows than show: where the view is, along the right.
        let rows = panel.tiles.len().div_ceil(layout::COLUMNS);
        if rows > l.rows {
            self.paint_grid_scroll(p, l, panel.tile_scroll, l.rows, rows);
        }
    }

    fn paint_grid_scroll(&self, p: &mut Painter<'_>, l: &layout::Layout, first: usize, shown: usize, total: usize) {
        let s = l.scale;
        let track = Rect::new(l.body.right - s.px(3), l.body.top, l.body.right, l.body.bottom);
        let height = (track.height() * shown as i32 / total as i32).max(s.px(16));
        let top = track.top + (track.height() - height) * first as i32 / (total - shown).max(1) as i32;
        theme::rounded(p, Rect::new(track.left, top, track.right, top + height), s.px(1), theme::scroll_thumb());
    }

    fn paint_grid_list(&self, p: &mut Painter<'_>, panel: &Panel) {
        let l = &panel.layout;
        let s = l.scale;
        let side = 16;
        let icon = s.px(side);
        for n in panel.scroll..panel.list_len() {
            let Some(rect) = panel.row_rect(n) else { break };
            let hot = panel.hot == Hot::Row(n);
            if hot {
                theme::rounded(p, rect, s.px(4), theme::menu_hot());
                if panel.keyboard {
                    panel::ring(p, rect, s);
                }
            }
            let text_x = rect.left + s.px(16) + icon + s.px(12);
            match panel.view {
                View::All => match &panel.all[n] {
                    state::Row::Letter(letter) => {
                        panel::text_in(p, rect, rect.left + s.px(16), letter, theme::accent(), true, s);
                    }
                    state::Row::Entry(entry) => {
                        let (picture, overlay) = self.grid_icon(entry, s.icon_source(side));
                        let (ix, iy) = (rect.left + s.px(16), rect.top + (rect.height() - icon) / 2);
                        picture.draw(p, ix, iy, icon);
                        if overlay {
                            icons::draw_shortcut_overlay(p, ix, iy, icon);
                        }
                        let name = panel::fit(&entry.name, rect.right - s.px(8) - text_x, false, panel::TEXT, s);
                        panel::text_in(p, rect, text_x, &name, theme::text(), false, s);
                    }
                },
                _ => {
                    let item = &panel.results[n];
                    if let Some(bitmap) = &item.icon {
                        let (ix, iy) = (rect.left + s.px(16), rect.top + (rect.height() - icon) / 2);
                        dock::paint::draw_icon(p, bitmap, ix, iy, icon);
                        if item.overlay {
                            icons::draw_shortcut_overlay(p, ix, iy, icon);
                        }
                    }
                    let detail_w = if item.accel.is_empty() { 0 } else { panel::width(&item.accel, false, panel::TEXT, s) + s.px(16) };
                    let label = panel::fit(&glyphs::plain(&item.label), rect.right - s.px(8) - detail_w - text_x, false, panel::TEXT, s);
                    panel::text_in(p, rect, text_x, &label, if item.enabled { theme::text() } else { theme::text_disabled() }, false, s);
                    if detail_w > 0 {
                        panel::text_in(p, rect, rect.right - s.px(8) - detail_w + s.px(16), &item.accel, theme::text_dim(), false, s);
                    }
                }
            }
        }
        if panel.list_len() > l.rows_shown() {
            self.paint_grid_scroll(p, l, panel.scroll, l.rows_shown(), panel.list_len());
        }
    }

    fn paint_grid_footer(&self, p: &mut Painter<'_>, panel: &Panel) {
        let l = &panel.layout;
        let s = l.scale;
        // The band: a little darker, under a line, its corners the Menu's.
        let band = Rect::new(l.footer.left + 1, l.footer.top, l.footer.right - 1, l.footer.bottom - 1);
        theme::rounded(p, Rect::new(band.left, band.top, band.right, band.bottom), s.px(7), theme::well());
        p.fill(Rect::new(band.left, band.top, band.right, band.top + s.px(8)), theme::well());
        p.hline(l.footer.left + 1, l.footer.right - 1, l.footer.top, theme::border());
        let hot_bg = |p: &mut Painter<'_>, hot: Hot, rect: Rect| {
            if panel.hot == hot {
                theme::rounded(p, rect, s.px(dock::paint::RADIUS), theme::menu_hot());
                if panel.keyboard {
                    panel::ring(p, rect, s);
                }
            }
        };
        // The user: their initial in a disc, and their name.
        if let Some(user) = &self.user {
            hot_bg(p, Hot::User, l.user);
            let d = s.px(28);
            let (cx, cy) = (l.user.left + s.px(8) + d / 2, l.user.top + l.user.height() / 2);
            let r = d as f32 / 2.0;
            for dy in -d / 2..=d / 2 {
                for dx in -d / 2..=d / 2 {
                    if ((dx * dx + dy * dy) as f32).sqrt() <= r - 0.3 {
                        p.pixel(cx + dx, cy + dy, theme::accent());
                    }
                }
            }
            let initial: String = user.user.name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
            let w = panel::width(&initial, true, panel::TEXT, s);
            let h = crate::win32::user::face_height(s.text(panel::TEXT), true);
            panel::text(p, cx - w / 2, cy - h / 2, &initial, theme::on_accent(), true, panel::TEXT, s);
            let x = cx + d / 2 + s.px(10);
            let name = panel::fit(&user.user.name, l.user.right - s.px(8) - x, false, panel::TEXT, s);
            panel::text_in(p, l.user, x, &name, theme::text(), false, s);
        }
        // Documents and power: square buttons with OTW's own icons
        // (#1815), power in the text's colour as a symbol.
        for (hot, rect, art) in [(Hot::Documents, l.documents, Art::Documents), (Hot::Power, l.power, Art::Power)] {
            hot_bg(p, hot, rect);
            let size = s.px(layout::BAND_ICON);
            icon_art::draw(p, art, rect.left + (rect.width() - size) / 2, rect.top + (rect.height() - size) / 2, size, theme::text());
        }
        // Their tips, under the pointer's or keyboard's highlight.
        let tip = match panel.hot {
            Hot::Documents => Some(("Documents", l.documents)),
            Hot::Power => Some(("Power", l.power)),
            _ => None,
        };
        if let (Some((text, rect)), false) = (tip, self.menu.as_ref().is_some_and(|m| m.owner == MenuOwner::Grid)) {
            dock::paint::tip(p, text, rect.left + rect.width() / 2, rect.top - s.px(4), self.screen.0, s);
        }
    }
}
