//! The Menu button's menu, the menu bar's and the context menus.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

impl Shell {
    // ── Menus ────────────────────────────────────────────────────────────

    /// The icon bitmaps' size for the shell's menus: 32 where 16 would be
    /// stretched at the shell's scale (#1772).
    pub(super) fn menu_icon_size(&self) -> i32 {
        self.bar_scale().icon_source(16)
    }

    pub(super) fn folder_menu(&self, dir: &[String], depth: usize) -> Vec<Item> {
        let Some(volume) = &self.volume else {
            return Vec::new();
        };
        let mut items = Vec::new();
        for entry in volume.list(dir).unwrap_or_default() {
            let path = join(dir, &entry.name);
            if entry.is_dir {
                if depth < 4 {
                    items.push(
                        Item::submenu(&entry.name, self.folder_menu(&path, depth + 1))
                            .icon(icons::builtin(Builtin::Folder), false),
                    );
                }
                continue;
            }
            let label = if matches!(extension(&entry.name).as_str(), "LNK" | "EXE") {
                stem(&entry.name).to_string()
            } else {
                entry.name.clone()
            };
            let (icon, _) = self.icon_for(&path, false, self.menu_icon_size(), 0);
            items.push(
                Item::command(&label.replace('&', "&&"), Command::Open(path)).icon(icon, false),
            );
        }
        items
    }

    /// The Start Menu's Programs: the user's and everyone's, folders of
    /// the same name merged.
    pub(super) fn programs_menu(&self) -> Vec<Item> {
        let mut items: Vec<Item> = Vec::new();
        for dir in &self.places.programs {
            for item in self.folder_menu(dir, 0) {
                let same = items.iter().position(|i| i.label.eq_ignore_ascii_case(&item.label) && matches!(i.kind, popup::Kind::Submenu(_)));
                match (same, &item.kind) {
                    (Some(index), popup::Kind::Submenu(more)) => {
                        if let popup::Kind::Submenu(list) = &mut items[index].kind {
                            list.extend(more.iter().cloned());
                        }
                    }
                    _ => items.push(item),
                }
            }
        }
        // Folders first, as each folder lists them.
        items.sort_by_key(|i| !matches!(i.kind, popup::Kind::Submenu(_)));
        items
    }

    pub(super) fn start_items(&self) -> Vec<Item> {
        let mut programs = match &self.volume {
            Some(volume) if volume.writable() => self.programs_menu(),
            _ => self
                .programs
                .iter()
                .map(|(name, path)| {
                    Item::command(stem(name), Command::Open(path.clone()))
                        .icon(self.icon_for(path, false, self.menu_icon_size(), 0).0, false)
                })
                .collect(),
        };
        if self.volume.is_some() {
            programs.push(
                Item::command("Windows Explorer", Command::Explore(Vec::new()))
                    .icon(icons::builtin(Builtin::Computer), false),
            );
        }
        let documents: Vec<Item> = self
            .volume
            .as_ref()
            .and_then(|v| v.list(&self.places.documents).ok())
            .unwrap_or_default()
            .into_iter()
            .take(15)
            .map(|entry| {
                let path = join(&self.places.documents, &entry.name);
                let icon = self.icon_for(&path, entry.is_dir, self.menu_icon_size(), 0).0;
                Item::command(&entry.name.replace('&', "&&"), Command::Open(path)).icon(icon, false)
            })
            .collect();
        let mut items = vec![
            Item::submenu("&Programs", programs).icon(icons::builtin(Builtin::Folder), false),
            Item::submenu("&Documents", documents).icon(icons::builtin(Builtin::Document), false),
            Item::command("&Help", Command::About)
                .icon(icons::builtin(Builtin::TextDocument), false),
            Item::command("&Run...", Command::Run).icon(icons::builtin(Builtin::Run), false),
            // The command prompt, in a console window.
            Item::command("&Terminal", Command::Open(terminal_path())).icon(icons::builtin(Builtin::Program), false),
            Item::command("&Settings", Command::Settings(None)).icon(icons::builtin(Builtin::Settings), false),
            Item::command("&Task Manager", Command::TaskManager).icon(icons::builtin(Builtin::Tasks), false),
        ];
        items.push(Item::separator());
        if let Some(user) = &self.user {
            items.push(Item::command("&Lock", Command::Lock).icon(icons::builtin(Builtin::Shield), false));
            items.push(Item::command(&format!("&Log Off {}...", user.user.name.replace('&', "&&")), Command::LogOff).icon(icons::builtin(Builtin::Run), false));
        }
        let restart = match &self.updates.staged {
            Some(version) => format!("R&estart and install OTW {version}..."),
            None => String::from("R&estart..."),
        };
        if self.can_sleep {
            items.push(Item::command("S&leep", Command::Sleep).icon(icons::builtin(Builtin::ShutDown), false));
        }
        items.push(Item::command(&restart, Command::Restart).icon(icons::builtin(Builtin::ShutDown), false));
        items.push(Item::command("Sh&ut Down...", Command::ShutDown).icon(icons::builtin(Builtin::ShutDown), false));
        items
    }

    pub(super) fn new_submenu(&self, place: Place) -> Item {
        let writable = self.place_writable(place);
        Item::submenu(
            "Ne&w",
            vec![
                Item::command("&Folder", Command::NewFolder)
                    .enabled(writable)
                    .icon(icons::builtin(Builtin::Folder), false),
                Item::separator(),
                Item::command("Text Document", Command::NewTextDocument)
                    .enabled(writable)
                    .icon(icons::builtin(Builtin::TextDocument), false),
            ],
        )
        .enabled(writable)
    }

    pub(super) fn bar_items(&self, index: usize) -> Vec<Item> {
        let selected = self.selected_path(Place::Explorer).is_some();
        let writable = self.place_writable(Place::Explorer);
        let at_root = self.zip_view().is_none() && self.explorer.as_ref().map_or(true, |e| self.volume.as_ref().and_then(|v| v.parent(&e.path)).is_none());
        match index {
            0 if self.zip_view().is_some() => vec![
                Item::command("&Open", Command::OpenSelection).enabled(selected).accel("Enter"),
                Item::separator(),
                Item::command("E&xtract All...", Command::ExtractAll(self.zip_view().map(|(zip, _)| zip).unwrap_or_default())).enabled(self.writable()),
                Item::separator(),
                Item::command("&Close", Command::Close).accel("Alt+F4"),
            ],
            1 => vec![
                Item::command("Cu&t", Command::Cut)
                    .enabled(selected && writable)
                    .accel("Ctrl+X"),
                Item::command("&Copy", Command::Copy)
                    .enabled(selected)
                    .accel("Ctrl+C"),
                Item::command("&Paste", Command::Paste)
                    .enabled(self.can_paste() && writable)
                    .accel("Ctrl+V"),
                Item::command("Paste &shortcut", Command::PasteShortcut).enabled(self.can_paste_shortcut() && writable),
                Item::separator(),
                Item::command("Select &All", Command::SelectAll).accel("Ctrl+A"),
            ],
            0 => vec![
                self.new_submenu(Place::Explorer),
                Item::separator(),
                Item::command("&Open", Command::OpenSelection)
                    .enabled(selected)
                    .accel("Enter"),
                Item::separator(),
                Item::command("&Delete", Command::Delete)
                    .enabled(selected && writable)
                    .accel("Del"),
                Item::command("Rena&me", Command::Rename)
                    .enabled(selected && writable)
                    .accel("F2"),
                Item::command("P&roperties", Command::Properties).accel("Alt+Enter"),
                Item::separator(),
                Item::command("&Close", Command::Close).accel("Alt+F4"),
            ],
            2 => vec![
                Item::command("&Refresh", Command::Refresh).accel("F5"),
                Item::command("&Up One Level", Command::Up)
                    .enabled(!at_root)
                    .accel("Backspace"),
            ],
            _ => vec![Item::command("&About OTW Desktop", Command::About)],
        }
    }

    pub(super) fn context_items(&self, place: Place) -> Vec<Item> {
        let writable = self.place_writable(place);
        let in_zip = place == Place::Explorer && self.zip_view().is_some();
        if in_zip {
            // Inside a ZIP file: open, copy, extract.
            let zip = self.zip_view().map(|(zip, _)| zip).unwrap_or_default();
            if self.selected_indices(place).is_empty() {
                return vec![
                    Item::command("R&efresh", Command::Refresh),
                    Item::separator(),
                    Item::command("E&xtract All...", Command::ExtractAll(zip)).enabled(self.writable()),
                ];
            }
            return vec![
                Item::command("&Open", Command::OpenSelection).default_item(),
                Item::separator(),
                Item::command("&Copy", Command::Copy),
                Item::separator(),
                Item::command("E&xtract All...", Command::ExtractAll(zip)).enabled(self.writable()),
            ];
        }
        let compress = Item::command("Compress to &ZIP file", Command::CompressZip).enabled(writable);
        if self.selected_indices(place).len() > 1 {
            let paths = self.selected_paths(place);
            return vec![
                Item::command("Cu&t", Command::Cut).enabled(writable && !paths.is_empty()),
                Item::command("&Copy", Command::Copy).enabled(!paths.is_empty()),
                Item::separator(),
                compress.enabled(writable && !paths.is_empty()),
                Item::separator(),
                Item::command("&Delete", Command::Delete).enabled(writable && !paths.is_empty()),
            ];
        }
        match self.selection(place) {
            Some(Target::Computer) => vec![
                Item::command("&Open", Command::OpenSelection).default_item(),
                Item::command("&Explore", Command::Explore(self.volume.as_ref().map(Volume::computer).unwrap_or_default())),
                Item::separator(),
                Item::command("P&roperties", Command::Properties),
            ],
            Some(Target::Path(path)) => {
                let folder = self.volume.as_ref().is_some_and(|v| v.is_dir(&path));
                let mut items = vec![Item::command("&Open", Command::OpenSelection).default_item()];
                if self.starts_program(&path) {
                    items.push(Item::command("Run as &administrator", Command::RunAsAdmin(path.clone())).icon(icons::builtin(Builtin::Shield), false));
                } else if !folder {
                    items.extend(self.open_with_menu(&path));
                }
                if folder {
                    items.push(Item::command("&Explore", Command::Explore(path.clone())));
                }
                if !folder && crate::win32::wallpaper::is_picture(path.last().map(String::as_str).unwrap_or("")) {
                    items.push(Item::command("Set as desktop &background", Command::SetWallpaper(path.clone())).icon(icons::builtin(Builtin::Picture), false));
                }
                let zip = !folder && extension(path.last().map(String::as_str).unwrap_or("")) == "ZIP";
                if zip {
                    items.push(Item::command("E&xtract All...", Command::ExtractAll(path.clone())).enabled(writable));
                    items.push(Item::command("Extract &here", Command::ExtractHere(path.clone())).enabled(writable));
                }
                items.extend([
                    Item::separator(),
                    Item::command("Cu&t", Command::Cut).enabled(writable),
                    Item::command("&Copy", Command::Copy),
                    Item::separator(),
                    compress,
                    Item::separator(),
                    Item::command("&Delete", Command::Delete).enabled(writable),
                    Item::command("Rena&me", Command::Rename).enabled(writable),
                    Item::separator(),
                    Item::command("P&roperties", Command::Properties),
                ]);
                items
            }
            None => {
                let mut items = vec![
                    Item::command("R&efresh", Command::Refresh),
                    Item::separator(),
                    Item::command("&Paste", Command::Paste).enabled(self.can_paste() && writable),
                    Item::command("Paste &shortcut", Command::PasteShortcut).enabled(self.can_paste_shortcut() && writable),
                    Item::separator(),
                    self.new_submenu(place),
                    Item::separator(),
                ];
                // The desktop itself: its screen's settings.
                if place == Place::Desktop {
                    items.push(Item::command("&Display settings", Command::Settings(Some(settings::Section::Display))).icon(icons::builtin(Builtin::Display), false));
                    items.push(Item::command("Per&sonalise", Command::Settings(Some(settings::Section::Personalise))).icon(icons::builtin(Builtin::Picture), false));
                }
                items.push(Item::command("P&roperties", Command::Properties));
                items
            }
        }
    }

    /// Whether opening `path` starts a program (a program, or a shortcut
    /// to one): it can be run as administrator.
    pub(super) fn starts_program(&self, path: &VolPath) -> bool {
        let name = path.last().map(String::as_str).unwrap_or("");
        match extension(name).as_str() {
            "EXE" => true,
            "LNK" => self.resolve_link(path).is_some_and(|(target, _)| extension(target.last().map(String::as_str).unwrap_or("")) == "EXE"),
            _ => false,
        }
    }

    /// The menu for a program in the Menu button's menu (right-clicked).
    pub(super) fn program_menu(&mut self, path: VolPath, (x, y): (i32, i32)) {
        let mut items = vec![Item::command("&Open", Command::Open(path.clone())).default_item()];
        if self.starts_program(&path) {
            items.push(Item::command("Run as &administrator", Command::RunAsAdmin(path)).icon(icons::builtin(Builtin::Shield), false));
        }
        let menu = Menu::open_scaled(items, Style::Icons, Anchor::Point(x, y), self.screen, self.bar_scale());
        self.menu = Some(OpenMenu { menu, owner: MenuOwner::Context(Place::Desktop) });
    }

    /// Open the Menu button's menu with `query` in its search field: the
    /// usual items while it is empty, else the best matches with the first
    /// one highlighted (Enter starts it).
    pub(super) fn open_start(&mut self, query: String) {
        let searching = !query.trim().is_empty();
        let items = if searching {
            self.search_items(&query)
        } else {
            self.start_items()
        };
        let mut menu = Menu::open_scaled(items, Style::Start, self.start_anchor(), self.screen, self.bar_scale());
        menu.search = query;
        if searching {
            menu.highlight_first();
        }
        self.menu = Some(OpenMenu {
            menu,
            owner: MenuOwner::Start,
        });
    }

    pub(super) fn start_anchor(&self) -> Anchor {
        Anchor::Above(self.start_rect().left, self.screen.1 - taskbar_height() - self.bar_scale().px(4))
    }

    /// What is typed in the Menu button's search field, if it is open.
    pub fn search_text(&self) -> Option<&str> {
        self.grid.as_ref().map(|panel| panel.query.as_str())
    }

    pub(super) fn open_menu(&mut self, owner: MenuOwner, at: Option<(i32, i32)>, highlight_first: bool) {
        // (A text box's own menu leaves everything else as it is.)
        if owner == MenuOwner::Field {
            return self.open_field_menu(at);
        }
        self.commit_rename();
        self.quick = None;
        self.close_overflow();
        self.tray_focus = None;
        if owner == MenuOwner::Start {
            // The Menu (#1797).
            self.open_grid();
            if highlight_first {
                self.grid_key(Key::Down, Mods::default());
            }
            return;
        }
        let (items, style, anchor) = match owner {
            MenuOwner::Start | MenuOwner::Dock(_) | MenuOwner::Grid => unreachable!(),
            MenuOwner::Bar(index) => {
                let rect = self.bar_rects().get(index).copied().unwrap_or_default();
                (self.bar_items(index), Style::Plain, Anchor::Below(rect))
            }
            MenuOwner::Context(place) => {
                let (x, y) = at.unwrap_or(self.context_anchor(place));
                (self.context_items(place), Style::Icons, Anchor::Point(x, y))
            }
            MenuOwner::Field => unreachable!(),
            MenuOwner::Window => {
                let (x, y) = at.unwrap_or_else(|| {
                    let e = self.explorer.as_ref().map(|e| e.rect).unwrap_or_default();
                    (e.left + 3, e.top + 3 + CAPTION)
                });
                (self.window_menu_items(), Style::Plain, Anchor::Point(x, y))
            }
        };
        let mut menu = Menu::open_scaled(items, style, anchor, self.screen, self.bar_scale());
        if highlight_first {
            menu.key(Key::Down);
        }
        self.menu = Some(OpenMenu { menu, owner });
    }

    /// Where a keyboard-opened context menu appears: at the selection.
    pub(super) fn context_anchor(&self, place: Place) -> (i32, i32) {
        match place {
            Place::Desktop => self.desktop_selected.map(|i| {
                let (cell, s) = (self.icon_cell(i), self.bar_scale());
                (cell.left + s.px(40), cell.top + s.px(40))
            }),
            Place::Explorer => self.explorer.as_ref().map(|e| {
                let rows = self.rows_rect(e);
                let row = e.selected.unwrap_or(0).saturating_sub(e.scroll) as i32;
                (rows.left + 40, rows.top + row * ROW_HEIGHT + ROW_HEIGHT)
            }),
        }
        .unwrap_or((self.screen.0 / 2, self.screen.1 / 2))
    }

    pub(super) fn menu_outcome(&mut self, outcome: Outcome) {
        let Some(owner) = self.menu.as_ref().map(|m| m.owner) else {
            return;
        };
        match outcome {
            Outcome::Chosen(Command::Field(command)) => {
                self.menu = None;
                self.field_command(command);
            }
            Outcome::Chosen(command) => {
                self.menu = None;
                let place = match owner {
                    MenuOwner::Bar(_) | MenuOwner::Window | MenuOwner::Field => Place::Explorer,
                    MenuOwner::Context(place) => place,
                    MenuOwner::Start | MenuOwner::Dock(_) | MenuOwner::Grid => Place::Desktop,
                };
                // The Menu stays open under a pin's change, and goes with
                // whatever else its menus start (#1797).
                if owner == MenuOwner::Grid && !matches!(command, Command::Dock(dock::Action::Pin(..))) {
                    self.close_grid();
                }
                self.execute(command, place);
            }
            Outcome::Dismiss => self.menu = None,
            Outcome::Next | Outcome::Previous => {
                if let MenuOwner::Bar(index) = owner {
                    let next = if outcome == Outcome::Next {
                        (index + 1) % BAR_MENUS.len()
                    } else {
                        (index + BAR_MENUS.len() - 1) % BAR_MENUS.len()
                    };
                    self.open_menu(MenuOwner::Bar(next), None, true);
                }
            }
            Outcome::None | Outcome::Changed => {}
        }
    }
}
