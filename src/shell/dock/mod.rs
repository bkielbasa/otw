//! The taskbar's program buttons (#1797), in the manner of current
//! desktop systems: the Menu button and one square button per program
//! holding only its icon, its windows grouped on it, with a mark under
//! the icon (running, in use, wants attention); pinned programs stay
//! while they do not run. Centred as a group (the default) or from the
//! left (Settings → Taskbar); the notification area and the clock stay
//! at the right (`tray`, `overflow`).
//!
//! - Click: a program not running starts; with one window, that window
//!   comes to the front (the window system's `PointerOutcome::Task`); with
//!   several, a list of them to pick from.
//! - Right-click (or the menu key): its windows, the program to start
//!   again, pin or unpin, close.
//! - Keys: Win+1..9 the Nth button (started, brought to the front, or
//!   its next window); Win+T gives the buttons the keyboard: arrows, Tab,
//!   Home and End go through them, Enter or Space is a click, the menu key
//!   (or Shift+F10) its menu, Esc gives the keyboard back.
//! - Too many to fit: the last place is a chevron with the rest.
//!
//! The layout (`layout`) is what is painted and hit tested.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod group;
pub mod layout;
pub mod paint;
pub mod pins;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

use super::*;
use crate::shell::icon_art::Picture;
use group::{Group, Source};
use paint::Look;
pub use pins::Pin;

/// The menu owner of the Menu button's own menu, the chevron's list, and
/// the empty bar's menu (`MenuOwner::Dock`; a program's button: its
/// index).
pub const MENU_BUTTON: usize = usize::MAX;
pub const CHEVRON: usize = usize::MAX - 1;
pub const EMPTY: usize = usize::MAX - 2;

/// A part of the taskbar's left side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Menu,
    Button(usize),
    Chevron,
}

impl Hit {
    /// Its owner of a menu (`MenuOwner::Dock`).
    fn owner(self) -> usize {
        match self {
            Hit::Menu => MENU_BUTTON,
            Hit::Button(index) => index,
            Hit::Chevron => CHEVRON,
        }
    }
}

/// A window a menu item names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// A program's window: its process and window.
    Window(u32, u32),
    Explorer,
    Settings,
    GetStarted,
    TaskManager,
}

/// What an item of the taskbar's menus (and the Menu's) asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// A window to the front.
    Show(Target),
    /// A window asked to close.
    Close(Target),
    /// Every window of a program (its key) asked to close.
    CloseAll(String),
    /// Start a program (one of the shell's own, or a program's file).
    Launch(Pin),
    /// As Win+N on the program's button (the chevron's list).
    Activate(String),
    /// Pin to (or unpin from) the taskbar or the Menu.
    Pin(pins::Place, Pin, bool),
    /// Settings → Taskbar.
    TaskbarSettings,
}

#[derive(Default)]
pub struct State {
    /// The programs that ran, in the order their buttons show (`group`).
    seen: RefCell<Vec<String>>,
    /// The windows as the window system last listed them (for the
    /// keyboard, which gets no list of its own).
    tasks: Vec<Task>,
    /// What has the keyboard (Win+T).
    pub focus: Option<Hit>,
    /// What the left button is held on.
    pressed: Option<Hit>,
    /// Where the pointer is over the buttons.
    hover: Option<(i32, i32)>,
    /// The pins and the alignment, as read for a user's key.
    kept: RefCell<Option<(String, Vec<Pin>, bool)>>,
}

impl Shell {
    // ── What is on the taskbar ───────────────────────────────────────────

    /// The taskbar's pins and alignment, for the logged-on user.
    fn dock_kept(&self) -> (Vec<Pin>, bool) {
        let hkcu = self.user_key();
        let mut kept = self.dock.kept.borrow_mut();
        if kept.as_ref().is_none_or(|(user, ..)| *user != hkcu) {
            let pins = pins::load(&hkcu, pins::Place::Taskbar, self.app_center_installed());
            *kept = Some((hkcu.clone(), pins, pins::centred(&hkcu)));
        }
        let (_, pins, centred) = kept.as_ref().expect("read above");
        (pins.clone(), *centred)
    }

    /// The pins on the taskbar.
    pub fn taskbar_pins(&self) -> Vec<Pin> {
        self.dock_kept().0
    }

    /// Whether the buttons are centred (else from the left).
    pub fn taskbar_centred(&self) -> bool {
        self.dock_kept().1
    }

    pub(super) fn set_taskbar_centred(&mut self, centred: bool) {
        pins::save_centred(&self.user_key(), centred);
        *self.dock.kept.borrow_mut() = None;
    }

    pub(super) fn app_center_installed(&self) -> bool {
        self.volume.as_ref().is_some_and(|v| v.exists(&volume::from_guest(pins::APP_CENTER)))
    }

    /// The key CMD.EXE's windows have: they group on the Terminal's pin.
    fn terminal_key(&self) -> String {
        format!("C:{}", path_text(&terminal_path())).to_uppercase()
    }

    /// Every window with a button: the shell's own, then the programs'.
    pub(super) fn dock_windows(&self, tasks: &[Task]) -> Vec<group::Window> {
        let mut out = Vec::new();
        let shell = |key: &str, title: String, active: bool, minimized: bool, source: Source| group::Window {
            key: key.into(),
            name: Pin::builtin(key).map(|p| p.name).unwrap_or_default(),
            title,
            active,
            flashing: false,
            minimized,
            source,
        };
        if let Some(e) = &self.explorer {
            let title = self.volume.as_ref().map(|v| v.title(&e.path)).unwrap_or_default();
            out.push(shell(pins::EXPLORER, title, self.focus == Focus::Explorer, e.minimized, Source::Explorer));
        }
        if self.settings.is_some() {
            out.push(shell(pins::SETTINGS, "Settings".into(), self.focus == Focus::Settings, false, Source::Settings));
        }
        if self.get_started().is_some() {
            out.push(shell(pins::GET_STARTED, get_started::window::TITLE.into(), self.focus == Focus::GetStarted, false, Source::GetStarted));
        }
        if self.taskmgr.is_some() {
            out.push(shell(pins::TASK_MANAGER, "Task Manager".into(), self.taskmgr_focus, false, Source::TaskManager));
        }
        let terminal = self.terminal_key();
        for (index, task) in tasks.iter().enumerate() {
            let mut key = group::key_of(&task.path, &task.program);
            if key == terminal {
                key = pins::TERMINAL.into();
            }
            // (A window of a program not known: a button of its own.)
            if key.is_empty() {
                key = if task.window == (0, 0) { format!("WINDOW:#{index}") } else { format!("WINDOW:{}:{}", task.window.0, task.window.1) };
            }
            let name = Pin::builtin(&key).map(|p| p.name).unwrap_or_else(|| group::name_of(if task.path.is_empty() { &task.program } else { &task.path }));
            out.push(group::Window {
                key,
                name,
                title: task.label.clone(),
                active: task.active && self.focus == Focus::Program && !self.taskmgr_focus,
                flashing: task.flashing,
                minimized: task.minimized,
                source: Source::Task(index),
            });
        }
        // Each program has a window in use of its own; only the front one
        // (the last) is the window in use on the screen.
        if let Some(front) = out.iter().rposition(|w| w.active) {
            for (index, window) in out.iter_mut().enumerate() {
                window.active &= index == front;
            }
        }
        out
    }

    /// The buttons, in order.
    pub fn dock_groups(&self, tasks: &[Task]) -> Vec<Group> {
        let (pins, _) = self.dock_kept();
        group::groups(&pins, &self.dock_windows(tasks), &mut self.dock.seen.borrow_mut())
    }

    /// The taskbar's buttons laid out for `count` programs.
    pub fn dock_layout(&self, count: usize) -> layout::Layout {
        let height = taskbar_height();
        let bar = layout::Bar {
            screen_width: self.screen.0,
            top: self.screen.1 - height,
            height,
            tray_left: self.tray_rect().left,
            scale: self.bar_scale(),
            centred: self.taskbar_centred(),
        };
        layout::layout(bar, count)
    }

    /// The buttons and their layout for the windows last listed.
    pub(super) fn dock_now(&self) -> (Vec<Group>, layout::Layout) {
        let groups = self.dock_groups(&self.dock.tasks);
        let layout = self.dock_layout(groups.len());
        (groups, layout)
    }

    /// The programs' buttons as they show now (for tests and scripted
    /// input): each one's key and rectangle.
    pub fn dock_buttons(&self) -> Vec<(String, Rect)> {
        self.dock_button_rects(&self.dock.tasks.clone())
    }

    /// The programs' buttons for `tasks`: each one's key and rectangle.
    pub fn dock_button_rects(&self, tasks: &[Task]) -> Vec<(String, Rect)> {
        let groups = self.dock_groups(tasks);
        let layout = self.dock_layout(groups.len());
        groups.into_iter().map(|g| g.key).zip(layout.buttons).collect()
    }

    /// What is at a point of the taskbar's left side.
    pub(super) fn dock_hit(&self, layout: &layout::Layout, x: i32, y: i32) -> Option<Hit> {
        if layout.menu.contains(x, y) {
            return Some(Hit::Menu);
        }
        if layout.chevron.is_some_and(|r| r.contains(x, y)) {
            return Some(Hit::Chevron);
        }
        layout.button_at(x, y).map(Hit::Button)
    }

    /// The owner (`MenuOwner::Dock`) of the menu the button at a point
    /// opens.
    pub(super) fn dock_owner_at(&self, x: i32, y: i32, tasks: &[Task]) -> Option<usize> {
        if y < self.screen.1 - taskbar_height() {
            return None;
        }
        let layout = self.dock_layout(self.dock_groups(tasks).len());
        self.dock_hit(&layout, x, y).map(Hit::owner)
    }

    /// The window system listed its windows again.
    pub(super) fn dock_observe(&mut self, tasks: &[Task]) {
        self.dock.tasks = tasks.to_vec();
        // (Drop programs gone from the order, add new ones.)
        let _ = self.dock_groups(tasks);
        if let Some(Hit::Button(index)) = self.dock.focus {
            let count = self.dock_now().1.buttons.len();
            if index >= count {
                self.dock.focus = (count > 0).then(|| Hit::Button(count - 1)).or(Some(Hit::Menu));
            }
        }
    }

    /// The icon of a button, `size` pixels (16 or 32): a pinned one keeps
    /// its pin's icon when the program runs (it does not change under the
    /// pointer); else its first window's. The shell's own and the App
    /// Center show OTW's own icon (#1815).
    pub(super) fn dock_icon(&self, group: &Group, tasks: &[Task], size: i32) -> Picture {
        if let Some(art) = pins::art_of(&group.key) {
            return Picture::Art(art);
        }
        if let Some(pin) = group.pin.as_ref().filter(|p| !p.launch.is_empty()) {
            return self.icon_for(&volume::from_guest(&pin.launch), false, size, 0).0;
        }
        match group.windows.iter().find_map(|w| match w.source {
            Source::Task(index) => tasks.get(index),
            _ => None,
        }) {
            Some(task) => self.window_icon(task.icon.as_ref(), &task.program, &task.path, size),
            None => Picture::Art(Art::Program),
        }
    }

    /// What a button shows (#1815): OTW's own icon for the shell's own
    /// and the App Center, else [`Self::dock_icon`] (a program without
    /// one of its own: the set's window).
    pub(super) fn dock_picture(&self, group: &Group, tasks: &[Task], size: i32) -> Picture {
        self.dock_icon(group, tasks, size)
    }

    // ── Painting ─────────────────────────────────────────────────────────

    pub(super) fn paint_dock(&self, p: &mut Painter<'_>, tasks: &[Task]) {
        let height = taskbar_height();
        let top = self.screen.1 - height;
        p.fill(Rect::new(0, top, self.screen.0, self.screen.1), theme::taskbar());
        p.hline(0, self.screen.0, top, theme::taskbar_edge());
        let s = self.bar_scale();
        let groups = self.dock_groups(tasks);
        let layout = self.dock_layout(groups.len());
        let hover = self.dock.hover.and_then(|(x, y)| self.dock_hit(&layout, x, y));
        let open = self.menu.as_ref().and_then(|m| match m.owner {
            MenuOwner::Dock(owner) => Some(owner),
            _ => None,
        });
        let look = |hit: Hit| Look {
            hot: hover == Some(hit),
            pressed: self.dock.pressed == Some(hit) && hover == Some(hit),
            focused: self.dock.focus == Some(hit),
            open: open == Some(hit.owner()),
        };
        let mut menu = look(Hit::Menu);
        menu.open |= self.grid_open();
        paint::menu_button(p, layout.menu, menu, s);
        let size = s.icon_source(paint::ICON);
        for (index, (group, rect)) in groups.iter().zip(&layout.buttons).enumerate() {
            let icon = self.dock_picture(group, tasks, size);
            paint::button(p, *rect, &icon, group.mark(), look(Hit::Button(index)), s);
        }
        if let Some(rect) = layout.chevron {
            // (Lit while a program behind it wants attention.)
            let hidden = &groups[layout.buttons.len()..];
            let mut chevron = look(Hit::Chevron);
            chevron.hot |= hidden.iter().any(|g| g.mark() == group::Mark::Attention);
            paint::chevron_button(p, rect, chevron, s);
        }
        if let Some((text, rect)) = self.dock_tip_of(&groups, &layout) {
            paint::tip(p, &text, rect.left + rect.width() / 2, top - s.px(6), self.screen.0, s);
        }
    }

    /// Whether the pointer or the keyboard is on a button, which may show a
    /// tip over the taskbar.
    pub(super) fn dock_tip_wanted(&self) -> bool {
        self.dock.hover.is_some() || self.dock.focus.is_some()
    }

    /// The tip of what the pointer (or the keyboard) is on, unless its
    /// menu is open: its text and the button it is over.
    fn dock_tip_of(&self, groups: &[Group], layout: &layout::Layout) -> Option<(String, Rect)> {
        let hover = self.dock.hover.and_then(|(x, y)| self.dock_hit(layout, x, y));
        let open = self.menu.as_ref().and_then(|m| match m.owner {
            MenuOwner::Dock(owner) => Some(owner),
            _ => None,
        });
        let hit = self.dock.focus.or(hover).filter(|hit| open != Some(hit.owner()) && !(hit == &Hit::Menu && self.grid_open()))?;
        let (text, rect) = match hit {
            Hit::Menu => ("Menu".to_owned(), layout.menu),
            Hit::Chevron => (format!("{} more", layout.hidden(groups.len())), layout.chevron.unwrap_or_default()),
            Hit::Button(index) => (groups.get(index).map(Group::tip).unwrap_or_default(), layout.buttons.get(index).copied().unwrap_or_default()),
        };
        (!text.is_empty()).then_some((text, rect))
    }

    /// The tip shown over the taskbar for `tasks`: its text, and where
    /// that is drawn (tests).
    pub fn dock_tip(&self, tasks: &[Task]) -> Option<(String, (i32, i32))> {
        let groups = self.dock_groups(tasks);
        let layout = self.dock_layout(groups.len());
        let (text, rect) = self.dock_tip_of(&groups, &layout)?;
        let s = self.bar_scale();
        let (_, shown, at) = paint::tip_place(&text, rect.left + rect.width() / 2, self.screen.1 - taskbar_height() - s.px(6), self.screen.0, s);
        Some((shown, at))
    }

    // ── The pointer ──────────────────────────────────────────────────────

    /// The pointer moved: whether a button's look or tip changed.
    pub(super) fn dock_move(&mut self, x: i32, y: i32) -> bool {
        let over = (y >= self.screen.1 - taskbar_height() && x < self.tray_rect().left).then_some((x, y));
        let layout = self.dock_now().1;
        let before = self.dock.hover.and_then(|(x, y)| self.dock_hit(&layout, x, y));
        self.dock.hover = over;
        before != over.and_then(|(x, y)| self.dock_hit(&layout, x, y))
    }

    /// The left button let go.
    pub(super) fn dock_up(&mut self) -> bool {
        self.dock.pressed.take().is_some()
    }

    /// A press on the taskbar left of the notification area.
    pub(super) fn dock_down(&mut self, x: i32, y: i32, button: Button, tasks: &[Task]) -> PointerOutcome {
        self.dock.tasks = tasks.to_vec();
        self.dock.focus = None;
        let groups = self.dock_groups(tasks);
        let layout = self.dock_layout(groups.len());
        let hit = self.dock_hit(&layout, x, y);
        if button == Button::Left {
            self.dock.pressed = hit;
        }
        match (hit, button) {
            (Some(Hit::Menu), Button::Left) => {
                self.toggle_grid();
                PointerOutcome::Handled
            }
            (Some(Hit::Chevron), _) => {
                self.dock_chevron_list(&groups, &layout, false);
                PointerOutcome::Handled
            }
            (Some(Hit::Button(index)), Button::Left) => self.dock_click(&groups, &layout, index, false),
            (Some(hit), Button::Right) => {
                self.dock_context(&groups, &layout, hit, false);
                PointerOutcome::Handled
            }
            (None, Button::Right) => {
                self.dock_open_menu(EMPTY, vec![Item::command("Taskbar settings", Command::Dock(Action::TaskbarSettings)).art(Art::Settings)], (x, x), false);
                PointerOutcome::Handled
            }
            _ => PointerOutcome::Handled,
        }
    }

    /// Button `index` clicked (or Enter on it): its program started, its
    /// one window shown, or its windows listed.
    fn dock_click(&mut self, groups: &[Group], layout: &layout::Layout, index: usize, keyboard: bool) -> PointerOutcome {
        let Some(group) = groups.get(index) else { return PointerOutcome::Handled };
        match group.windows.as_slice() {
            [] => {
                if let Some(pin) = group.pin.clone() {
                    self.dock_action(Action::Launch(pin));
                }
                PointerOutcome::Handled
            }
            [one] => match (one.source, keyboard) {
                (Source::Task(task), false) => {
                    self.focus = Focus::Program;
                    PointerOutcome::Task(task)
                }
                (source, _) => {
                    if let Some(target) = self.dock_target(source) {
                        self.dock_show(target, true);
                    }
                    PointerOutcome::Handled
                }
            },
            windows => {
                let items = windows.iter().filter_map(|w| self.dock_window_item(w)).collect();
                let rect = layout.buttons.get(index).copied().unwrap_or_default();
                self.dock_open_menu(index, items, (rect.left, rect.right), keyboard);
                PointerOutcome::Handled
            }
        }
    }

    /// The window a group's window is.
    fn dock_target(&self, source: Source) -> Option<Target> {
        Some(match source {
            Source::Task(index) => {
                let (pid, hwnd) = self.dock.tasks.get(index)?.window;
                Target::Window(pid, hwnd)
            }
            Source::Explorer => Target::Explorer,
            Source::Settings => Target::Settings,
            Source::GetStarted => Target::GetStarted,
            Source::TaskManager => Target::TaskManager,
        })
    }

    /// A window's row in a list: its title, picking it shows it.
    fn dock_window_item(&self, window: &group::Window) -> Option<Item> {
        let target = self.dock_target(window.source)?;
        let title = if window.title.is_empty() { window.name.clone() } else { window.title.clone() };
        let icon = match window.source {
            Source::Task(index) => self.dock.tasks.get(index).map(|t| self.window_icon(t.icon.as_ref(), &t.program, &t.path, self.menu_icon_size())),
            _ => pins::art_of(&window.key).map(Picture::Art),
        };
        let mut item = Item::command(&title.replace('&', "&&"), Command::Dock(Action::Show(target)));
        if let Some(icon) = icon {
            item = item.icon(icon, false);
        }
        if window.active {
            item = item.default_item();
        }
        Some(item)
    }

    /// The pin a group can be pinned by: its own, the shell's, or its
    /// program's file.
    fn dock_pin_of(&self, group: &Group) -> Option<Pin> {
        if let Some(pin) = &group.pin {
            return Some(pin.clone());
        }
        if let Some(pin) = Pin::builtin(&group.key) {
            return Some(pin);
        }
        let path = group.windows.iter().find_map(|w| match w.source {
            Source::Task(index) => self.dock.tasks.get(index).map(|t| t.path.clone()).filter(|p| !p.is_empty()),
            _ => None,
        })?;
        Some(Pin::program(&path, &path, &group.name))
    }

    /// The menu of a button (or of the Menu button).
    fn dock_context(&mut self, groups: &[Group], layout: &layout::Layout, hit: Hit, keyboard: bool) {
        let (items, rect) = match hit {
            Hit::Menu => (
                vec![
                    Item::command("Explorer", Command::Explore(Vec::new())).art(Art::Computer),
                    Item::command("Settings", Command::Settings(None)).art(Art::Settings),
                    Item::command("Task Manager", Command::TaskManager).art(Art::TaskManager),
                    Item::command("Run...", Command::Run).art(Art::Run),
                    Item::separator(),
                    Item::command("Taskbar settings", Command::Dock(Action::TaskbarSettings)).art(Art::Settings),
                ],
                layout.menu,
            ),
            Hit::Chevron => return self.dock_chevron_list(groups, layout, keyboard),
            Hit::Button(index) => {
                let Some(group) = groups.get(index) else { return };
                let mut items: Vec<Item> = Vec::new();
                if group.windows.len() > 1 {
                    items.extend(group.windows.iter().filter_map(|w| self.dock_window_item(w)));
                    items.push(Item::separator());
                }
                let pin = self.dock_pin_of(group);
                if let Some(pin) = &pin {
                    let name = if group.name.is_empty() { pin.name.clone() } else { group.name.clone() };
                    items.push(Item::command(&name.replace('&', "&&"), Command::Dock(Action::Launch(pin.clone()))).icon(self.dock_icon(group, &self.dock.tasks, self.menu_icon_size()), false));
                    let pinned = group.pin.is_some();
                    let label = if pinned { "Unpin from taskbar" } else { "Pin to taskbar" };
                    items.push(Item::command(label, Command::Dock(Action::Pin(pins::Place::Taskbar, pin.clone(), !pinned))));
                }
                match group.windows.len() {
                    0 => {}
                    1 => {
                        if let Some(target) = self.dock_target(group.windows[0].source) {
                            items.push(Item::separator());
                            items.push(Item::command("Close window", Command::Dock(Action::Close(target))));
                        }
                    }
                    _ => {
                        items.push(Item::separator());
                        items.push(Item::command("Close all windows", Command::Dock(Action::CloseAll(group.key.clone()))));
                    }
                }
                (items, layout.buttons.get(index).copied().unwrap_or_default())
            }
        };
        self.dock_open_menu(hit.owner(), items, (rect.left, rect.right), keyboard);
    }

    /// The chevron's list: the programs that did not fit.
    fn dock_chevron_list(&mut self, groups: &[Group], layout: &layout::Layout, keyboard: bool) {
        let tasks = self.dock.tasks.clone();
        let items = groups[layout.buttons.len().min(groups.len())..]
            .iter()
            .map(|g| {
                let label = if g.tip().is_empty() { g.key.clone() } else { g.tip() };
                Item::command(&label.replace('&', "&&"), Command::Dock(Action::Activate(g.key.clone()))).icon(self.dock_icon(g, &tasks, self.menu_icon_size()), false)
            })
            .collect();
        let rect = layout.chevron.unwrap_or_default();
        self.dock_open_menu(CHEVRON, items, (rect.left, rect.right), keyboard);
    }

    /// A menu above the taskbar, centred over `span` (left and right).
    fn dock_open_menu(&mut self, owner: usize, items: Vec<Item>, (left, right): (i32, i32), keyboard: bool) {
        if items.is_empty() {
            return;
        }
        self.close_grid();
        self.quick = None;
        self.close_overflow();
        self.tray_focus = None;
        let s = self.bar_scale();
        let bottom = self.screen.1 - taskbar_height() - s.px(6);
        let width = Menu::open_scaled(items.clone(), Style::Icons, Anchor::Above(0, bottom), self.screen, s).rect().width();
        let x = (left + right) / 2 - width / 2;
        let mut menu = Menu::open_scaled(items, Style::Icons, Anchor::Above(x, bottom), self.screen, s);
        if keyboard {
            menu.key(Key::Down);
        }
        self.menu = Some(OpenMenu { menu, owner: MenuOwner::Dock(owner) });
    }

    // ── What the menus ask for ───────────────────────────────────────────

    /// Show a window: a program's through the window system (its process
    /// and window, as the launcher's "Switch to it"), the shell's own
    /// here.
    fn dock_show(&mut self, target: Target, toggle: bool) {
        match target {
            Target::Window(pid, hwnd) => {
                self.focus = Focus::Program;
                self.taskmgr_focus = false;
                self.switch_to_window(pid, hwnd);
            }
            Target::Explorer => {
                if toggle && self.foreground_explorer() {
                    self.execute(Command::Minimize, Place::Explorer);
                } else {
                    if let Some(explorer) = self.explorer.as_mut() {
                        explorer.minimized = false;
                    }
                    self.focus_explorer();
                }
            }
            Target::Settings => self.focus_settings(),
            Target::GetStarted => self.use_window(ShellWindow::GetStarted),
            Target::TaskManager => self.open_task_manager(),
        }
    }

    fn dock_close(&mut self, target: Target) {
        match target {
            Target::Window(pid, hwnd) => {
                // As Task Manager's End task asks (`procs::ask_to_close`).
                const WM_CLOSE: u32 = 0x0010;
                crate::win32::xmsg::deliver_to(
                    pid,
                    crate::win32::xmsg::Message { id: 0, from: 0, thread: 0, hwnd, message: WM_CLOSE, wparam: 0, lparam: 0, high: (0, 0), wide: true, kind: crate::win32::xmsg::Kind::Posted, data: None },
                );
            }
            Target::Explorer => self.execute(Command::Close, Place::Explorer),
            Target::Settings => self.close_settings(),
            Target::GetStarted => self.close_get_started(),
            Target::TaskManager => self.close_task_manager(),
        }
    }

    /// Start what `pin` names.
    fn dock_launch(&mut self, pin: &Pin) {
        let command = match pin.key.as_str() {
            pins::EXPLORER => Command::Explore(Vec::new()),
            pins::SETTINGS => Command::Settings(None),
            pins::TERMINAL => Command::Open(terminal_path()),
            pins::TASK_MANAGER => Command::TaskManager,
            pins::RUN => Command::Run,
            pins::HELP => Command::About,
            pins::GET_STARTED => Command::GetStarted,
            _ if pin.launch.is_empty() => return,
            _ => Command::Open(volume::from_guest(&pin.launch)),
        };
        self.execute(command, Place::Desktop);
    }

    pub(super) fn dock_action(&mut self, action: Action) {
        match action {
            Action::Show(target) => self.dock_show(target, false),
            Action::Close(target) => self.dock_close(target),
            Action::CloseAll(key) => {
                let groups = self.dock_groups(&self.dock.tasks.clone());
                let targets: Vec<Target> = groups.iter().filter(|g| g.key == key).flat_map(|g| g.windows.iter().filter_map(|w| self.dock_target(w.source))).collect();
                for target in targets {
                    self.dock_close(target);
                }
            }
            Action::Launch(pin) => self.dock_launch(&pin),
            Action::Activate(key) => {
                let groups = self.dock_groups(&self.dock.tasks.clone());
                if let Some(index) = groups.iter().position(|g| g.key == key) {
                    self.dock_activate(&groups, index);
                }
            }
            Action::Pin(place, pin, on) => {
                let hkcu = self.user_key();
                let list = pins::load(&hkcu, place, self.app_center_installed());
                pins::save(&hkcu, place, &pins::with(list, &pin, on));
                *self.dock.kept.borrow_mut() = None;
                self.refresh_grid();
            }
            Action::TaskbarSettings => self.open_settings(settings::Section::Taskbar),
        }
    }

    /// Win+N on button `index`: its program started; its window shown;
    /// with several, the one after the window in use.
    fn dock_activate(&mut self, groups: &[Group], index: usize) {
        let Some(group) = groups.get(index) else { return };
        if group.windows.is_empty() {
            if let Some(pin) = group.pin.clone() {
                self.dock_launch(&pin);
            }
            return;
        }
        let next = match group.windows.iter().position(|w| w.active) {
            Some(active) => (active + 1) % group.windows.len(),
            None => 0,
        };
        if let Some(target) = self.dock_target(group.windows[next].source) {
            self.dock_show(target, false);
        }
    }

    // ── The keyboard ─────────────────────────────────────────────────────

    /// Win+1..9: the Nth button.
    pub(super) fn dock_number(&mut self, n: usize) -> bool {
        self.close_grid();
        self.menu = None;
        let groups = self.dock_groups(&self.dock.tasks.clone());
        self.dock_activate(&groups, n.saturating_sub(1));
        true
    }

    /// Win+T: the buttons get the keyboard, on the first program's.
    pub(super) fn dock_focus(&mut self) -> bool {
        self.close_grid();
        self.menu = None;
        self.close_panel(false);
        self.close_overflow();
        self.tray_focus = None;
        let shown = self.dock_now().1.buttons.len();
        self.dock.focus = Some(if shown > 0 { Hit::Button(0) } else { Hit::Menu });
        true
    }

    pub(super) fn dock_has_keyboard(&self) -> bool {
        self.dock.focus.is_some()
    }

    /// A key while the buttons have the keyboard.
    pub(super) fn dock_key(&mut self, key: Key, mods: Mods) -> bool {
        let (groups, layout) = self.dock_now();
        let mut order = vec![Hit::Menu];
        order.extend((0..layout.buttons.len()).map(Hit::Button));
        order.extend(layout.chevron.map(|_| Hit::Chevron));
        let at = self.dock.focus.and_then(|f| order.iter().position(|h| *h == f)).unwrap_or(0);
        let last = order.len() - 1;
        let next = match key {
            Key::Left | Key::Up => Some(at.saturating_sub(1)),
            Key::Right | Key::Down => Some((at + 1).min(last)),
            Key::Tab if mods.shift => Some((at + last) % order.len()),
            Key::Tab => Some((at + 1) % order.len()),
            Key::Home => Some(0),
            Key::End => Some(last),
            _ => None,
        };
        if let Some(next) = next {
            self.dock.focus = Some(order[next]);
            return true;
        }
        let hit = order[at];
        match key {
            Key::Escape => self.dock.focus = None,
            Key::Enter | Key::Char(' ') => match hit {
                Hit::Menu => {
                    self.dock.focus = None;
                    self.open_grid();
                }
                Hit::Chevron => self.dock_chevron_list(&groups, &layout, true),
                Hit::Button(index) => {
                    let several = groups.get(index).is_some_and(|g| g.windows.len() > 1);
                    if several {
                        self.dock_click(&groups, &layout, index, true);
                    } else {
                        self.dock.focus = None;
                        self.dock_activate(&groups, index);
                    }
                }
            },
            Key::Apps => self.dock_context(&groups, &layout, hit, true),
            Key::F10 if mods.shift => self.dock_context(&groups, &layout, hit, true),
            _ => {}
        }
        true
    }
}
