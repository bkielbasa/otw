//! Pointer input: clicks, drags, resizing, the cursor's shape and the
//! wheel.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

impl Shell {
    // ── Input ────────────────────────────────────────────────────────────

    pub(super) fn double_click(&mut self, target: ClickTarget) -> bool {
        let now = crate::shell::now();
        let double = matches!(&self.last_click, Some((last, time)) if *last == target && now.duration_since(*time) < DOUBLE_CLICK);
        self.last_click = if double { None } else { Some((target, now)) };
        double
    }

    pub(super) fn in_explorer(&self, x: i32, y: i32) -> bool {
        self.explorer
            .as_ref()
            .is_some_and(|e| !e.minimized && e.rect.contains(x, y))
    }

    /// A button press. `program_hit` says whether a program window is under
    /// the pointer (the shell's folder window may still be in front of it).
    pub fn pointer_down(
        &mut self,
        x: i32,
        y: i32,
        button: Button,
        program_hit: bool,
        tasks: &[Task],
    ) -> PointerOutcome {
        self.captured = false;
        self.caret_restart();
        // A text box's menu, over everything else.
        if self.field_menu_press(x, y, button) {
            self.captured = true;
            return PointerOutcome::Handled;
        }
        let before = self.text_box_place();
        self.dialog_settle();
        let outcome = self.pointer_down_outer(x, y, button, program_hit, tasks);
        // The Menu goes when something else took over (#1797).
        self.grid_settle();
        // The dialog it was open over is the shell's again (#2297).
        self.dialog_settle();
        // A press that gave a text box the keyboard put the caret there.
        if button == Button::Left && !self.text_drag {
            self.text_box_follow(x, y, before);
        }
        outcome
    }

    pub(super) fn pointer_down_outer(
        &mut self,
        x: i32,
        y: i32,
        button: Button,
        program_hit: bool,
        tasks: &[Task],
    ) -> PointerOutcome {
        if let Some(screen) = &self.power {
            if button == Button::Left {
                let choice = screen.click(x, y, self.screen);
                self.power_chosen(choice);
            }
            self.captured = true;
            return PointerOutcome::Handled;
        }
        if self.elevation.is_some() {
            if self.text_box_press(x, y, button, TextAt::Elevation) {
                self.captured = true;
                return PointerOutcome::Handled;
            }
            if button == Button::Left {
                let screen = self.screen;
                let request = self.elevation.as_mut().expect("shown").click(x, y, screen);
                self.elevation_request(request);
            }
            self.captured = true;
            return PointerOutcome::Handled;
        }
        if self.login.is_some() {
            // The layout in the corner: the next one.
            if self.login_layout_rect().is_some_and(|r| r.contains(x, y)) {
                if button == Button::Left {
                    self.cycle_layout(false);
                }
                self.captured = true;
                return PointerOutcome::Handled;
            }
            if self.text_box_press(x, y, button, TextAt::Login) {
                self.captured = true;
                return PointerOutcome::Handled;
            }
            if button == Button::Left {
                let screen = self.screen;
                let request = self.login.as_mut().expect("shown").click(x, y, screen);
                self.login_request(request);
            }
            self.captured = true;
            return PointerOutcome::Handled;
        }
        // The screenshot overlay takes every press; the countdown's pill
        // calls it off.
        if let Some(outcome) = self.capture_down(x, y, button == Button::Left) {
            self.captured = true;
            return outcome;
        }
        if self.text_box_press(x, y, button, TextAt::Launcher) || self.text_box_press(x, y, button, TextAt::Clip) {
            self.captured = true;
            return PointerOutcome::Handled;
        }
        if let Some(outcome) = self.launcher_down(x, y, button) {
            self.captured = true;
            return outcome;
        }
        if let Some(outcome) = self.clip_down(x, y, button) {
            self.captured = true;
            return outcome;
        }
        let outcome = self.pointer_down_inner(x, y, button, program_hit, tasks);
        self.captured = outcome != PointerOutcome::Unhandled;
        outcome
    }

    pub(super) fn pointer_down_inner(
        &mut self,
        x: i32,
        y: i32,
        button: Button,
        program_hit: bool,
        tasks: &[Task],
    ) -> PointerOutcome {
        // Outside the Menu that is open over a dialog: the dialog's (#2297).
        self.menu_over_dialog_press(x, y);
        // In a dialog's text box: the caret, a selection, its menu.
        if self.text_box_press(x, y, button, TextAt::Dialog) {
            return PointerOutcome::Handled;
        }
        if button == Button::Left && self.conflict_press(x, y) {
            return PointerOutcome::Handled;
        }
        // A dialog is laid out at 100 % (#1802); the rest of a press
        // goes nowhere while one is shown.
        let on_screen = (x, y);
        let (x, y) = self.dialog.as_ref().map_or((x, y), |d| d.point(x, y));
        if let (Some(dialog), Button::Left) = (&mut self.dialog, button) {
            // A program of the URL chooser's, or its check box (a double
            // click on a program: OK).
            if let DialogKind::ChooseUrl(chooser) = &dialog.kind {
                let (left, top, right) = Self::chooser_area(dialog);
                let row = chooser.rows(left, top, right).iter().position(|r| r.contains(x, y));
                let tick = chooser.always_rect(left, top, right).contains(x, y);
                if let Some(index) = row {
                    let double = self.double_click(ClickTarget::Chooser(index));
                    if let Some(Dialog { kind: DialogKind::ChooseUrl(chooser), .. }) = &mut self.dialog {
                        chooser.selected = index;
                    }
                    if double {
                        self.dialog_choice(DialogButton::Ok);
                    }
                    return PointerOutcome::Handled;
                }
                if tick {
                    if let Some(Dialog { kind: DialogKind::ChooseUrl(chooser), .. }) = &mut self.dialog {
                        chooser.always = !chooser.always;
                    }
                    return PointerOutcome::Handled;
                }
            }
        }
        if let Some(dialog) = &mut self.dialog {
            // A suggestion of the Run dialog's, clicked.
            if let Some(index) = Self::run_list_rects(dialog).iter().position(|r| r.contains(x, y)) {
                if let DialogKind::Run(run) = &mut dialog.kind {
                    run.pick(index);
                }
                return PointerOutcome::Handled;
            }
        }
        if let Some(dialog) = &self.dialog {
            if button == Button::Left && dialog.area().contains(x, y) {
                if let Some((choice, _)) = Self::dialog_buttons(dialog)
                    .into_iter()
                    .find(|(_, r)| r.contains(x, y))
                {
                    self.dialog_choice(choice);
                } else if Self::dialog_close_rect(dialog).contains(x, y) {
                    let cancel = match dialog.kind {
                        DialogKind::Message => DialogButton::Ok,
                        DialogKind::Prompt(_) | DialogKind::Hung(_) => DialogButton::Choice(1),
                        DialogKind::Stopped => DialogButton::Choice(0),
                        DialogKind::Overwrite | DialogKind::Extract { .. } | DialogKind::SaveAs { .. } | DialogKind::ChooseUrl(_) | DialogKind::Conflict(_) => DialogButton::Cancel,
                        _ => DialogButton::No,
                    };
                    self.dialog_choice(cancel);
                } else {
                    // Its caption: the dialog moves with the pointer
                    // while the button is held (#2295).
                    self.dialog_caption_press(on_screen.0, on_screen.1);
                }
            }
            return PointerOutcome::Handled;
        }
        // The progress window is modal.
        if self.job_shown() {
            self.job_down(x, y, button);
            return PointerOutcome::Handled;
        }
        self.tray_focus = None;
        self.dock.focus = None;
        if let Some(outcome) = self.centre_down(x, y, button) {
            return outcome;
        }
        if self.text_box_press(x, y, button, TextAt::Panel) {
            return PointerOutcome::Handled;
        }
        if let Some(outcome) = self.panel_down(x, y, button) {
            return outcome;
        }
        if let Some(open) = &mut self.menu {
            if open.menu.contains(x, y) {
                if button == Button::Left {
                    let outcome = open.menu.click(x, y);
                    self.menu_outcome(outcome);
                }
                return PointerOutcome::Handled;
            }
            let owner = open.owner;
            self.menu = None;
            // Clicking the button that opened a menu just closes it.
            if let MenuOwner::Bar(index) = owner {
                if self
                    .bar_rects()
                    .get(index)
                    .is_some_and(|r| self.explorer.as_ref().is_some_and(|e| e.on_screen(*r).contains(x, y)))
                {
                    return PointerOutcome::Handled;
                }
            }
            // (A taskbar button's, #1797; a press elsewhere in the Menu
            // only closes the Menu's menu.)
            if let MenuOwner::Dock(owner) = owner {
                if self.dock_owner_at(x, y, tasks) == Some(owner) {
                    return PointerOutcome::Handled;
                }
            }
            if owner == MenuOwner::Grid && self.grid.as_ref().is_some_and(|g| g.layout.rect.contains(x, y)) {
                return PointerOutcome::Handled;
            }
        }
        // The Menu (#1797).
        if let Some(outcome) = self.grid_down(x, y, button) {
            return outcome;
        }
        if self.text_box_press(x, y, button, TextAt::Rename) {
            return PointerOutcome::Handled;
        }
        if let Some(rename) = &self.rename {
            if self.rename_rect(rename).is_some_and(|r| r.contains(x, y)) {
                return PointerOutcome::Handled;
            }
            self.commit_rename();
        }
        if let Some(outcome) = self.notice_down(x, y, button) {
            return outcome;
        }
        // The grid of hidden icons and ^ (over Task Manager).
        if let Some(outcome) = self.overflow_down(x, y, button) {
            return outcome;
        }
        // Get started (#2439), over the shell's other windows on top.
        if let Some(outcome) = self.get_started_down(x, y, button) {
            return outcome;
        }
        // The picture viewer (#616), the markup window (#615) and Task
        // Manager are on top of the other windows (the one used last in
        // front).
        if self.viewer.over_markup {
            if let Some(outcome) = self.viewer_down(x, y, button == Button::Left) {
                return outcome;
            }
        }
        if let Some(outcome) = self.markup_down(x, y, button == Button::Left) {
            return outcome;
        }
        if let Some(outcome) = self.viewer_down(x, y, button == Button::Left) {
            return outcome;
        }
        if let Some(outcome) = self.task_manager_down(x, y, button) {
            return outcome;
        }
        if y >= self.screen.1 - taskbar_height() {
            return self.taskbar_click(x, y, button, tasks);
        }
        match self.shell_window_at(x, y, program_hit) {
            Some(ShellWindow::Settings) => {
                if self.text_box_press(x, y, button, TextAt::Settings) {
                    return PointerOutcome::Handled;
                }
                self.focus_settings();
                if button == Button::Left && self.begin_resize(Resizable::Settings, x, y) {
                    return PointerOutcome::Handled;
                }
                self.settings_down(x, y, button);
                return PointerOutcome::Handled;
            }
            Some(ShellWindow::Explorer) => {
                self.focus_explorer();
                if button == Button::Left && self.begin_resize(Resizable::Explorer, x, y) {
                    return PointerOutcome::Handled;
                }
                self.explorer_down(x, y, button);
                return PointerOutcome::Handled;
            }
            None => {}
        }
        if program_hit {
            self.focus = Focus::Program;
            return PointerOutcome::Unhandled;
        }
        self.focus = Focus::Desktop;
        let hit = (0..self.icons.len()).find(|&i| self.icon_hit(i).contains(x, y));
        let deferred = match (hit, button) {
            (Some(index), Button::Left) => self.press_item(Place::Desktop, index, x, y),
            _ => false,
        };
        if !deferred {
            self.click_select(Place::Desktop, hit, button);
        }
        self.set_drag_paths(Place::Desktop);
        if let (Some(index), Button::Left, false) = (hit, button, self.mods.ctrl || self.mods.shift) {
            if self.double_click(ClickTarget::Icon(index)) {
                self.file_drag = None;
                self.execute(Command::OpenSelection, Place::Desktop);
            }
        }
        PointerOutcome::Handled
    }

    pub(super) fn taskbar_click(&mut self, x: i32, y: i32, button: Button, tasks: &[Task]) -> PointerOutcome {
        if self.update_icon_rect().is_some_and(|r| r.contains(x, y)) {
            self.dismiss_app_banners(notice::UPDATES);
            self.open_settings(settings::Section::Updates);
            return PointerOutcome::Handled;
        }
        if self.bell_rect().is_some_and(|r| r.contains(x, y)) {
            self.bell_click(button);
            return PointerOutcome::Handled;
        }
        if let Some(icon) = self.tray_icon_at(x, y).filter(|icon| tray::view_of(*icon).is_some()) {
            self.tray_click(icon, button);
            return PointerOutcome::Handled;
        }
        if let Some(index) = self.program_icon_at(x, y) {
            return self.program_icon_down(index, button, x, y, false);
        }
        // The Menu button and the programs' buttons (#1797).
        self.dock_down(x, y, button, tasks)
    }

    pub(super) fn explorer_down(&mut self, x: i32, y: i32, button: Button) {
        let Some(e) = &self.explorer else {
            return;
        };
        // On the screen (a drag's start), and in the window's 100 % layout
        // (#1802).
        let (sx, sy) = (x, y);
        let (x, y) = e.point(x, y);
        if button == Button::Left {
            if Self::close_rect(e).contains(x, y) {
                return self.execute(Command::Close, Place::Explorer);
            }
            if Self::max_rect(e).contains(x, y) {
                let command = if e.restore.is_some() {
                    Command::Restore
                } else {
                    Command::Maximize
                };
                return self.execute(command, Place::Explorer);
            }
            if Self::min_rect(e).contains(x, y) {
                return self.execute(Command::Minimize, Place::Explorer);
            }
            if Self::icon_rect(e).contains(x, y) {
                let a = e.on_screen(Rect::sized(e.area().left + 3, e.area().top + 3 + CAPTION, 0, 0));
                return self.open_menu(MenuOwner::Window, Some((a.left, a.top)), false);
            }
            if Self::caption_rect(e).contains(x, y) {
                let (maximized, origin) = (e.restore.is_some(), (e.rect.left, e.rect.top));
                if self.double_click(ClickTarget::Caption) {
                    let command = if maximized {
                        Command::Restore
                    } else {
                        Command::Maximize
                    };
                    return self.execute(command, Place::Explorer);
                }
                // A maximized window does not move.
                if !maximized {
                    self.drag = Some((sx - origin.0, sy - origin.1));
                }
                return;
            }
            if let Some(index) = self.bar_rects().iter().position(|r| r.contains(x, y)) {
                return self.open_menu(MenuOwner::Bar(index), None, false);
            }
            if Self::up_rect(e).contains(x, y) {
                return self.execute(Command::Up, Place::Explorer);
            }
            if self.overflows(e) && self.scroll_rect(e).contains(x, y) {
                return self.scroll_click(y);
            }
        }
        let rows = self.rows_rect(e);
        if !rows.contains(x, y) {
            return;
        }
        let index = e.scroll + ((y - rows.top) / ROW_HEIGHT) as usize;
        let hit = (index < e.entries.len()).then_some(index);
        // A press on an item may become a drag of what is selected (#517).
        let deferred = match (hit, button) {
            (Some(index), Button::Left) if self.zip_view().is_none() => self.press_item(Place::Explorer, index, sx, sy),
            _ => false,
        };
        if !deferred {
            self.click_select(Place::Explorer, hit, button);
        }
        self.set_drag_paths(Place::Explorer);
        if let (Some(index), Button::Left, false) = (hit, button, self.mods.ctrl || self.mods.shift) {
            if self.double_click(ClickTarget::Row(index)) {
                self.file_drag = None;
                self.execute(Command::OpenSelection, Place::Explorer);
            } else if self.zip_view().is_some() {
                // Files inside a ZIP file can be dragged out.
                self.zip_drag = Some((sx, sy, false));
            }
        }
    }

    pub(super) fn scroll_click(&mut self, y: i32) {
        let Some(e) = &self.explorer else {
            return;
        };
        let bar = self.scroll_rect(e);
        let visible = self.visible_rows(e);
        let max = e.entries.len().saturating_sub(visible);
        let thumb = user::scroll_thumb(
            bar.height(),
            user::SCROLL_SIZE,
            0,
            e.entries.len() as i32 - 1,
            e.scroll as i32,
            visible as u32,
        );
        let offset = y - bar.top;
        let delta: isize = if offset < user::SCROLL_SIZE {
            -1
        } else if offset >= bar.height() - user::SCROLL_SIZE {
            1
        } else {
            match thumb {
                Some((start, _)) if offset < start => -(visible as isize),
                Some((start, size)) if offset >= start + size => visible as isize,
                _ => 0,
            }
        };
        if let Some(explorer) = self.explorer.as_mut() {
            explorer.scroll = (explorer.scroll as isize + delta).clamp(0, max as isize) as usize;
        }
    }

    pub fn pointer_up(
        &mut self,
        x: i32,
        y: i32,
        button: Button,
        program_hit: bool,
    ) -> PointerOutcome {
        if button == Button::Left && self.text_box_release() {
            self.captured = false;
            return PointerOutcome::Handled;
        }
        if let Some(outcome) = self.capture_up(x, y) {
            self.captured = false;
            return outcome;
        }
        if let Some(outcome) = self.markup_up(x, y) {
            self.captured = false;
            return outcome;
        }
        if let Some(outcome) = self.viewer_up(x, y) {
            self.captured = false;
            return outcome;
        }
        let captured = std::mem::take(&mut self.captured);
        self.drag = None;
        self.resize = None;
        self.dialog_drag_end();
        self.dock_up();
        if let Some(outcome) = self.overflow_up(x, y, button) {
            return outcome;
        }
        if self.panel_up() {
            return PointerOutcome::Handled;
        }
        // Files dragged out of a ZIP file, dropped on the desktop.
        if let Some((_, _, true)) = self.zip_drag.take() {
            if button == Button::Left && !program_hit && !self.in_explorer(x, y) && y < self.screen.1 - taskbar_height() {
                self.drop_from_zip(x, y);
            }
            return PointerOutcome::Handled;
        }
        // Files dragged from the folder window or the desktop, dropped
        // (#517).
        if button == Button::Left && self.file_drag_up(x, y, program_hit) {
            return PointerOutcome::Handled;
        }
        self.file_drag = None;
        if self.secure_shown() {
            return PointerOutcome::Handled;
        }
        if let Some(window) = &mut self.settings {
            window.drag = None;
        }
        if let Some(window) = &mut self.taskmgr {
            window.drag = None;
        }
        if let Some(window) = &mut self.get_started.window {
            window.drag = None;
        }
        if let Some((index, pressed)) = self.tray_press.take() {
            if pressed == button {
                return PointerOutcome::Tray(index, TrayEvent::Up(button));
            }
        }
        if button == Button::Right
            && self.dialog.is_none()
            && self.menu.is_none()
            && y < self.screen.1 - taskbar_height()
        {
            let explorer_hit = self.shell_window_at(x, y, program_hit) == Some(ShellWindow::Explorer);
            if explorer_hit {
                let e = self.explorer.as_ref().unwrap();
                let (lx, ly) = e.point(x, y);
                if self.rows_rect(e).contains(lx, ly) {
                    self.open_menu(MenuOwner::Context(Place::Explorer), Some((x, y)), false);
                }
                return PointerOutcome::Handled;
            }
            if !program_hit && self.shell_window_at(x, y, program_hit).is_none() {
                self.open_menu(MenuOwner::Context(Place::Desktop), Some((x, y)), false);
                return PointerOutcome::Handled;
            }
        }
        if captured {
            PointerOutcome::Handled
        } else {
            PointerOutcome::Unhandled
        }
    }

    /// The resize border of one of the shell's windows at a point (HTLEFT
    /// and so on): none while maximized.
    pub(super) fn resize_hit(&self, target: Resizable, x: i32, y: i32) -> Option<i32> {
        let rect = match target {
            Resizable::Settings => self.settings.as_ref()?.rect,
            Resizable::Explorer => {
                let e = self.explorer.as_ref().filter(|e| !e.minimized && e.restore.is_none())?;
                e.rect
            }
        };
        cursor::frame_hit(rect, x, y, cursor::BORDER, cursor::CORNER)
    }

    /// Start resizing `target` if the press is on its border.
    pub(super) fn begin_resize(&mut self, target: Resizable, x: i32, y: i32) -> bool {
        let Some(hit) = self.resize_hit(target, x, y) else {
            return false;
        };
        let start = match target {
            Resizable::Settings => self.settings.as_ref().map(|w| w.rect),
            Resizable::Explorer => self.explorer.as_ref().map(|e| e.rect),
        };
        let Some(start) = start else {
            return false;
        };
        self.resize = Some(Resize { target, hit, start, from: (x, y) });
        true
    }

    pub(super) fn resize_to(&mut self, resize: Resize, x: i32, y: i32) {
        let (dx, dy) = (x - resize.from.0, y - resize.from.1);
        let work = Rect::new(0, 0, self.screen.0, self.screen.1 - taskbar_height());
        match resize.target {
            Resizable::Settings => {
                if let Some(window) = self.settings.as_mut() {
                    let rect = cursor::resized(resize.start, resize.hit, dx, dy, settings::Window::min_size());
                    window.set_rect(keep_caption(rect, work));
                }
            }
            Resizable::Explorer => {
                if let Some(explorer) = self.explorer.as_mut() {
                    let rect = cursor::resized(resize.start, resize.hit, dx, dy, EXPLORER_MIN);
                    explorer.rect = keep_caption(rect, work);
                    let visible = self.explorer.as_ref().map(|e| self.visible_rows(e)).unwrap_or(1);
                    if let Some(explorer) = self.explorer.as_mut() {
                        let max = explorer.entries.len().saturating_sub(visible);
                        explorer.scroll = explorer.scroll.min(max);
                    }
                }
            }
        }
    }

    /// The pointer's shape the shell shows at a point: None where a
    /// program's window is in front (its own cursor shows). `program_hit`
    /// says whether a program's window is under the pointer.
    pub fn cursor(&self, x: i32, y: i32, program_hit: bool) -> Option<Shape> {
        if self.secure_shown() {
            return Some(Shape::Arrow);
        }
        if let Some(shape) = self.capture_cursor(x, y) {
            return Some(shape);
        }
        let free = self.dialog.is_none() && !self.menu.as_ref().is_some_and(|m| m.menu.contains(x, y));
        let viewer = self.viewer_cursor(x, y).filter(|_| free);
        if let Some(shape) = viewer.filter(|_| self.viewer.over_markup) {
            return Some(shape);
        }
        if let Some(shape) = self.markup_cursor(x, y).filter(|_| free) {
            return Some(shape);
        }
        if let Some(shape) = viewer {
            return Some(shape);
        }
        if let Some(resize) = &self.resize {
            return Some(Shape::for_hit_test(resize.hit).unwrap_or(Shape::Arrow));
        }
        if self.captured || self.dialog.is_some() || self.menu.as_ref().is_some_and(|m| m.menu.contains(x, y)) || self.grid.as_ref().is_some_and(|g| g.layout.rect.contains(x, y)) {
            return Some(Shape::Arrow);
        }
        let border = |target| self.resize_hit(target, x, y).and_then(Shape::for_hit_test).unwrap_or(Shape::Arrow);
        if y >= self.screen.1 - taskbar_height() || self.taskmgr.as_ref().is_some_and(|w| w.rect.contains(x, y)) || self.get_started.window.as_ref().is_some_and(|w| w.rect.contains(x, y)) {
            return Some(Shape::Arrow);
        }
        match self.shell_window_at(x, y, program_hit) {
            Some(ShellWindow::Settings) => return Some(border(Resizable::Settings)),
            Some(ShellWindow::Explorer) => return Some(border(Resizable::Explorer)),
            None => {}
        }
        if program_hit {
            return None;
        }
        Some(Shape::Arrow)
    }

    /// Pointer motion; returns whether the shell consumed it.
    pub fn pointer_move(&mut self, x: i32, y: i32) -> bool {
        if self.text_box_drag(x) {
            return true;
        }
        if let Some(changed) = self.field_menu_hover(x, y) {
            return changed;
        }
        if self.secure_shown() {
            return false;
        }
        if let Some(changed) = self.capture_move(x, y) {
            return changed;
        }
        // A dialog held by its caption goes with the pointer (#2295).
        if self.dialog_drag_move(x, y) {
            return true;
        }
        let over_free = self.dialog.is_none() && self.menu.is_none() && !self.launcher_open();
        let viewer_free = over_free && !(self.screenshots.markup.as_ref().is_some_and(|e| e.rect.contains(x, y)) && !self.viewer.over_markup);
        let markup_free = over_free && !(self.viewer.window.as_ref().is_some_and(|v| v.rect.contains(x, y)) && self.viewer.over_markup);
        if let Some(changed) = self.viewer_move(x, y, viewer_free) {
            return changed;
        }
        if let Some(changed) = self.markup_move(x, y, markup_free) {
            return changed;
        }
        if self.launcher_open() {
            return self.launcher_move(x, y);
        }
        if self.clip_open() {
            return self.clip_move(x, y);
        }
        if self.panel_move(x, y) {
            return true;
        }
        if self.centre_move(x, y) {
            return true;
        }
        if self.notice_move(x, y) {
            return true;
        }
        // An icon of the notification area dragged (#500).
        if self.overflow_move(x, y) {
            return true;
        }
        // The Menu's highlight follows the pointer (#1797).
        if self.menu.is_none() && self.grid_move(x, y) {
            return true;
        }
        // Tooltips over the notification area (and the grid of hidden
        // icons), and over the taskbar's buttons (#1797).
        let over_tray = self.tray_rect().contains(x, y) || self.overflow_grid().is_some_and(|(r, _)| r.contains(x, y));
        let previous = self.hover_target();
        self.hover = over_tray.then_some((x, y));
        self.program_icon_hover(x, y);
        let dock_changed = self.dock_move(x, y);
        if self.hover_target() != previous || dock_changed {
            return true;
        }
        if let Some(changed) = self.file_drag_move(x, y) {
            return changed;
        }
        if let Some((from_x, from_y, moving)) = &mut self.zip_drag {
            if !*moving && ((x - *from_x).abs() > 4 || (y - *from_y).abs() > 4) {
                *moving = true;
            }
            if *moving {
                return true;
            }
        }
        let screen = self.screen;
        if let Some(resize) = self.resize {
            self.resize_to(resize, x, y);
            return true;
        }
        if self.settings.as_mut().is_some_and(|window| window.drag_to(x, y, screen)) {
            return true;
        }
        if self.taskmgr.as_mut().is_some_and(|window| window.drag_to(x, y, screen)) {
            return true;
        }
        if self.get_started.window.as_mut().is_some_and(|window| window.drag_to(x, y, screen)) {
            return true;
        }
        if let Some((grab_x, grab_y)) = self.drag {
            if let Some(explorer) = self.explorer.as_mut() {
                let (w, h) = (explorer.rect.width(), explorer.rect.height());
                let left = (x - grab_x).clamp(-w + 40, screen.0 - 40);
                let top = (y - grab_y).clamp(0, screen.1 - taskbar_height() - panel::Scale::shell().px(CAPTION));
                explorer.rect = Rect::sized(left, top, w, h);
            }
            return true;
        }
        if let Some(open) = &mut self.menu {
            if let MenuOwner::Bar(index) = open.owner {
                let at = self.explorer.as_ref().map_or((x, y), |e| e.point(x, y));
                if let Some(other) = self.bar_rects().iter().position(|r| r.contains(at.0, at.1)) {
                    if other != index {
                        self.open_menu(MenuOwner::Bar(other), None, false);
                    }
                    return true;
                }
            }
            if let Some(open) = &mut self.menu {
                open.menu.hover(x, y);
            }
            return true;
        }
        self.captured
    }

    pub fn wheel(&mut self, x: i32, y: i32, lines: i32) -> bool {
        if self.secure_shown() || self.capturing() {
            return false;
        }
        // Alt+Tab's switcher, over everything: on to the next window.
        if self.switcher_wheel(lines) {
            return true;
        }
        if self.launcher_wheel(lines) || self.clip_wheel(lines) {
            return true;
        }
        // The Menu's lists (#1797).
        if self.menu.is_none() && self.grid_wheel(x, y, lines) {
            return true;
        }
        // The picture viewer and the markup window: their zoom (#616, #631).
        if self.dialog.is_none() && self.menu.is_none() {
            if let Some(changed) = self.top_window_wheel(x, y, lines) {
                return changed;
            }
        }
        if self.speaker_wheel(x, y, lines) {
            return true;
        }
        // The files in the way, compared.
        if let Some(Dialog { kind: DialogKind::Conflict(ask), rect, .. }) = &mut self.dialog {
            if rect.contains(x, y) {
                ask.wheel(lines);
                return true;
            }
        }
        // The clock's panel: the months.
        if self.quick.as_mut().is_some_and(|q| q.wheel(x, y, lines)) {
            return true;
        }
        if self.centre_wheel(x, y, lines) {
            return true;
        }
        // Settings' pages are laid out at 100 % (#1802).
        let at = self.settings.as_ref().map_or((x, y), |w| w.point(x, y));
        if let Some(page) = self.settings.as_mut().filter(|w| w.section == settings::Section::Notifications && w.rect.contains(x, y)).and_then(|w| w.notifications.as_mut()) {
            page.wheel(lines);
            return true;
        }
        if let Some(page) = self.settings.as_mut().filter(|w| w.section == settings::Section::Fonts && w.rect.contains(x, y)).and_then(|w| w.fonts.as_mut()) {
            page.wheel(lines);
            return true;
        }
        if let Some(window) = self.taskmgr.as_mut().filter(|w| w.rect.contains(x, y)) {
            window.wheel(lines);
            return true;
        }
        // Settings -> Keyboard: the user's layouts (#711).
        if let Some(page) = self.settings.as_mut().filter(|w| w.section == settings::Section::Keyboard).and_then(|w| w.keyboard.as_mut()).filter(|p| p.rect.contains(at.0, at.1)) {
            page.wheel(lines);
            return true;
        }
        // Settings -> About: the whole page (#1843).
        if let Some(page) = self.settings.as_mut().filter(|w| w.section == settings::Section::About).and_then(|w| w.about.as_mut()).filter(|p| p.rect.contains(at.0, at.1)) {
            page.wheel(lines);
            return true;
        }
        if let Some(page) = self.settings.as_mut().filter(|w| w.section == settings::Section::Apps).and_then(|w| w.apps.as_mut()).filter(|p| p.rect.contains(at.0, at.1)) {
            page.wheel(lines);
            return true;
        }
        if let Some(page) = self.settings.as_mut().filter(|w| w.section == settings::Section::Display).and_then(|w| w.display.as_mut()).filter(|p| p.list_rect().contains(at.0, at.1)) {
            page.wheel(lines);
            return true;
        }
        if let Some(page) = self.settings.as_mut().filter(|w| w.section == settings::Section::Personalise).and_then(|w| w.personalise.as_mut()).filter(|p| p.chooser.is_some() && p.list_rect().contains(at.0, at.1)) {
            page.wheel(lines);
            return true;
        }
        if let Some(page) = self.settings.as_mut().filter(|w| w.section == settings::Section::DateTime).and_then(|w| w.datetime.as_mut()).filter(|p| p.scroll_rect().contains(at.0, at.1)) {
            page.wheel(lines);
            return true;
        }
        let shown = self.settings.as_mut().filter(|w| w.section == settings::Section::Firewall).and_then(|w| w.firewall.as_mut());
        if let Some(panel) = shown.filter(|p| p.list_rect().contains(at.0, at.1)) {
            panel.wheel(lines);
            return true;
        }
        let Some(e) = &self.explorer else {
            return false;
        };
        if !e.rect.contains(x, y) || self.focus != Focus::Explorer {
            return false;
        }
        let max = e.entries.len().saturating_sub(self.visible_rows(e)) as i32;
        if let Some(explorer) = self.explorer.as_mut() {
            explorer.scroll = (explorer.scroll as i32 - lines * 3).clamp(0, max) as usize;
        }
        true
    }
}
