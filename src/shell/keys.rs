//! Key input and the dialogs' choices.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

impl Shell {
    pub(super) fn dialog_choice(&mut self, choice: DialogButton) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        match (dialog.kind, choice) {
            (DialogKind::Confirm(Confirmed::Delete(path)), DialogButton::Yes) => {
                self.bin.last.clear();
                self.delete_confirmed(path);
                self.viewer_sync();
            }
            (DialogKind::Confirm(Confirmed::DeleteForever(paths)), DialogButton::Yes) => {
                for path in paths {
                    self.delete_forever(path);
                    if self.dialog.is_some() {
                        break;
                    }
                }
                self.viewer_sync();
            }
            (DialogKind::Confirm(Confirmed::ShutDown), DialogButton::Yes) => self.quit = true,
            (DialogKind::Confirm(Confirmed::Restart), DialogButton::Yes) => self.restart = true,
            (DialogKind::Confirm(Confirmed::Elevate(operation, path)), DialogButton::Yes) => {
                self.elevate_then(Pending::Explorer(operation), "File Operation", &path)
            }
            (DialogKind::Run(run), DialogButton::Ok) => self.run_command(&run.edit.text, false),
            (DialogKind::ChooseUrl(chooser), DialogButton::Ok) => self.open_chosen_url(&chooser),
            (DialogKind::Confirm(Confirmed::DeleteAll(paths)), DialogButton::Yes) => {
                self.bin.last.clear();
                for path in paths {
                    self.delete_confirmed(path);
                    if self.dialog.is_some() {
                        break;
                    }
                }
            }
            (DialogKind::SaveAs { from, edit, picture }, DialogButton::Ok) => self.save_screenshot_as(from, &edit.text, picture),
            (DialogKind::Extract { zip, edit }, DialogButton::Ok) => {
                let dest = compressed::parse_location(&edit.text);
                self.extract(ExtractRequest { zip, pick: None, dest, after: After::Explore });
            }
            (DialogKind::Conflict(ask), DialogButton::Ok) => {
                if ask.can_continue() {
                    self.conflict_answered(*ask, None);
                } else {
                    // Continue waits for a choice for every file.
                    self.show_conflict(*ask);
                }
            }
            // Cancelled: nothing done; a program's drop is let go of.
            (DialogKind::Conflict(ask), _) => {
                if let Some(id) = ask.op.drop {
                    crate::win32::dragdrop::shell_drop_done(id);
                }
            }
            (DialogKind::Overwrite, choice) => self.answer_job(match choice {
                DialogButton::Replace => archive::Answer::Replace,
                DialogButton::ReplaceAll => archive::Answer::ReplaceAll,
                DialogButton::Skip => archive::Answer::Skip,
                _ => archive::Answer::Cancel,
            }),
            // Allowing what changes the computer takes an administrator.
            (DialogKind::Prompt(request), DialogButton::Choice(0)) if request.kind == prompt::Kind::Change => {
                let program = request.app_path.clone();
                self.elevate_then(Pending::Answer(request), "OTW Firewall", &program)
            }
            (DialogKind::Prompt(request), DialogButton::Choice(choice)) => self.answer_prompt(request.id, choice),
            (DialogKind::Hung(pid), DialogButton::Choice(0)) => self.end_processes(vec![pid], true),
            (DialogKind::Hung(pid), _) => self.waited.push(pid),
            (DialogKind::Confirm(Confirmed::Show(path)), DialogButton::Yes) => self.open_path(path, 0),
            (DialogKind::Confirm(Confirmed::EndTree(pid)), DialogButton::Yes) => {
                let tree = crate::win32::procs::tree(pid, &crate::win32::procs::snapshot());
                self.end_processes(tree, true);
            }
            _ => {}
        }
    }

    /// A key press. Returns whether the shell consumed it; when a program
    /// has the focus, only shell-wide keys are taken.
    pub fn key(&mut self, key: Key, mods: Mods) -> bool {
        let handled = self.key_now(key, mods);
        // The Menu goes when something else took over (#1797).
        self.grid_settle();
        handled
    }

    fn key_now(&mut self, key: Key, mods: Mods) -> bool {
        // A text box's caret shows at once, its blink begun again (#647).
        self.caret_restart();
        if let Some(screen) = &self.power {
            let choice = screen.key(key, mods);
            return self.power_chosen(choice);
        }
        // A text box's menu takes the keys while open; the menu key or
        // Shift+F10 in a text box opens it.
        if self.field_menu_key(key, mods) {
            return true;
        }
        if let Some(screen) = &mut self.elevation {
            let request = screen.key(key, mods);
            self.elevation_request(request);
            return true;
        }
        // Win+Space (Win+Shift+Space: back): the next keyboard layout,
        // the log-on screen too (#505).
        if mods.logo && key == Key::Char(' ') && self.power.is_none() {
            return self.layout_hotkey(mods.shift);
        }
        if let Some(login) = &mut self.login {
            let request = login.key(key, mods);
            return self.login_request(request);
        }
        // Settings, Launcher recording a shortcut takes every key, the
        // shell's own shortcuts too (they are what it is told about, #589).
        if self.recording_hotkey() {
            self.settings_key(key, mods);
            return true;
        }
        // The screenshot overlay takes every key; the screenshot keys
        // (Print Screen, Win+Shift+S) are the shell's whoever has the
        // keyboard.
        if let Some(changed) = self.capture_key_in(key, mods) {
            return changed;
        }
        if self.screenshot_key(key, mods) {
            return true;
        }
        // The launcher's shortcut, whoever has the keyboard; and every
        // key while it is open.
        if self.launcher_takes_key(key, mods) {
            return true;
        }
        // Clipboard history's panel (Win+V) takes every key while open.
        if self.clip_takes_key(key, mods) {
            return true;
        }
        // Esc ends the shell's drag of files, nothing dropped (#704).
        if key == Key::Escape && !mods.ctrl && self.cancel_file_drag() {
            return true;
        }
        // The logo key's shortcuts, whoever has the keyboard.
        if mods.logo && key != Key::Logo {
            return self.logo_shortcut(key, mods);
        }
        if self.dialog.is_some() || self.menu.is_some() {
            self.quick = None;
            self.tray_focus = None;
            self.close_centre();
            self.notify.banner_focus = None;
        }
        let system_key = key == Key::Logo || (key == Key::Escape && mods.ctrl);
        if self.notify.centre.is_some() && !system_key {
            return self.centre_key(key, mods);
        }
        if self.notify.has_keyboard() && !system_key {
            return self.banner_key(key, mods);
        }
        if self.quick.is_some() && !system_key {
            return self.panel_key(key, mods);
        }
        if (self.overflow_open() || self.overflow.drag.is_some()) && !system_key {
            return self.overflow_key(key, mods);
        }
        if self.tray_focus.is_some() && !system_key {
            return self.tray_key(key, mods);
        }
        // The taskbar's buttons after Win+T (#1797), but for a menu of
        // theirs.
        if self.dock_has_keyboard() && !system_key && self.menu.is_none() {
            return self.dock_key(key, mods);
        }
        // Ctrl+Shift+Esc: Task Manager, whoever has the keyboard.
        if key == Key::Escape && mods.ctrl && mods.shift {
            self.open_task_manager();
            return true;
        }
        if key == Key::Logo || (key == Key::Escape && mods.ctrl) {
            self.quick = None;
            self.tray_focus = None;
            self.close_centre();
            self.notify.banner_focus = None;
            // The Menu (#1797).
            if self.grid_open() {
                self.close_grid();
            } else if self.dialog.is_none() {
                self.open_menu(MenuOwner::Start, None, false);
            }
            return true;
        }
        // Ctrl+Shift+Enter in Run: as administrator.
        if key == Key::Enter && mods.ctrl && mods.shift {
            if let Some(Dialog { kind: DialogKind::Run(run), .. }) = &self.dialog {
                let text = run.edit.text.clone();
                self.dialog = None;
                self.run_command(&text, true);
                return true;
            }
        }
        if self.conflict_key(key) {
            return true;
        }
        if let Some(dialog) = &mut self.dialog {
            let choice = match (&mut dialog.kind, key) {
                (DialogKind::Hung(_), Key::Enter | Key::Escape) => Some(DialogButton::Choice(1)),
                // (Its buttons' underlined letters, #872: reached by key,
                // it is answered by key.)
                (DialogKind::Hung(_), Key::Char('c' | 'C')) => Some(DialogButton::Choice(0)),
                (DialogKind::Hung(_), Key::Char('w' | 'W')) => Some(DialogButton::Choice(1)),
                (DialogKind::Stopped, Key::Enter | Key::Escape) => Some(DialogButton::Choice(0)),
                (_, Key::Enter) => Some(match dialog.kind {
                    DialogKind::Confirm(_) => DialogButton::Yes,
                    DialogKind::Prompt(_) => DialogButton::Choice(0),
                    DialogKind::Overwrite => DialogButton::Replace,
                    _ => DialogButton::Ok,
                }),
                (DialogKind::Overwrite | DialogKind::Extract { .. } | DialogKind::SaveAs { .. } | DialogKind::ChooseUrl(_), Key::Escape) => Some(DialogButton::Cancel),
                (DialogKind::ChooseUrl(chooser), key) => {
                    chooser.key(key);
                    None
                }
                (DialogKind::Extract { edit, .. } | DialogKind::SaveAs { edit, .. }, key) => {
                    edit.key(key, mods);
                    None
                }
                (DialogKind::Prompt(_), Key::Escape) => Some(DialogButton::Choice(1)),
                (DialogKind::Message, Key::Escape) => Some(DialogButton::Ok),
                (DialogKind::Confirm(_), Key::Escape | Key::Char('n') | Key::Char('N')) => {
                    Some(DialogButton::No)
                }
                (DialogKind::Confirm(_), Key::Char('y') | Key::Char('Y')) => {
                    Some(DialogButton::Yes)
                }
                (DialogKind::Confirm(Confirmed::Elevate(..)), Key::Char('c') | Key::Char('C')) => Some(DialogButton::Yes),
                (DialogKind::Run(run), key) => (!run.key(key, mods)).then_some(DialogButton::Cancel),
                _ => None,
            };
            if let Some(choice) = choice {
                self.dialog_choice(choice);
            }
            return true;
        }
        if self.job_shown() {
            if key == Key::Escape {
                self.cancel_job();
            }
            return true;
        }
        // The Menu (#1797), but for a menu over it.
        if self.grid_open() && self.menu.is_none() {
            return self.grid_key(key, mods);
        }
        if let Some(open) = self.menu.as_ref().filter(|m| m.owner == MenuOwner::Start) {
            // Ctrl+Shift+Enter: the highlighted program as administrator.
            if key == Key::Enter && mods.ctrl && mods.shift {
                match open.menu.hot_command() {
                    Some(Command::Open(path)) => {
                        self.menu = None;
                        self.run_as_admin(path);
                        return true;
                    }
                    Some(Command::RunText(text)) => {
                        self.menu = None;
                        self.run_command(&text, true);
                        return true;
                    }
                    _ => {}
                }
            }
            if !mods.ctrl && !mods.alt {
                let mut query = open.menu.search.clone();
                let edited = match key {
                    Key::Char(ch) => {
                        query.push(ch);
                        true
                    }
                    Key::Backspace => query.pop().is_some(),
                    _ => false,
                };
                if edited {
                    self.open_start(query);
                    return true;
                }
                if key == Key::Backspace {
                    return true;
                }
            }
        }
        if let Some(open) = &mut self.menu {
            let outcome = if key == Key::F10 || (key == Key::Char(' ') && mods.alt) {
                Outcome::Dismiss
            } else {
                open.menu.key(key)
            };
            self.menu_outcome(outcome);
            return true;
        }
        if self.viewer_focused() {
            return self.viewer_key(key, mods);
        }
        if self.markup_focused() {
            return self.markup_key(key, mods);
        }
        if self.taskmgr_focus && self.taskmgr.is_some() {
            self.task_manager_key(key, mods);
            return true;
        }
        if self.settings.is_some() && self.focus == Focus::Settings {
            self.settings_key(key, mods);
            return true;
        }
        if let Some(rename) = &mut self.rename {
            match key {
                Key::Enter => self.commit_rename(),
                Key::Escape => self.rename = None,
                key => {
                    rename.edit.key(key, mods);
                }
            }
            return true;
        }
        let place = match self.focus {
            Focus::Program => return false,
            Focus::Explorer if self.explorer_visible() => Place::Explorer,
            _ => Place::Desktop,
        };
        // Shift+Delete deletes for good; Ctrl+Z puts back what the last
        // delete put in the Recycle Bin (#586).
        if key == Key::Delete && mods.shift && !mods.ctrl && !mods.alt {
            self.ask_delete(place, true);
            return true;
        }
        if matches!(key, Key::Char('z' | 'Z')) && mods.ctrl && !mods.alt && !mods.shift {
            return self.undo_delete();
        }
        // Shortcut keys shared by the desktop and folder windows.
        let command = match (key, mods.ctrl, mods.alt, mods.shift) {
            (Key::Enter, _, true, _) => Some(Command::Properties),
            (Key::Enter, ..) => Some(Command::OpenSelection),
            (Key::Delete, ..) => Some(Command::Delete),
            (Key::F2, ..) => Some(Command::Rename),
            (Key::F5, ..) => Some(Command::Refresh),
            (Key::Char('c') | Key::Char('C'), true, ..) => Some(Command::Copy),
            (Key::Char('x') | Key::Char('X'), true, ..) => Some(Command::Cut),
            (Key::Char('v') | Key::Char('V'), true, ..) => Some(Command::Paste),
            (Key::Char('a') | Key::Char('A'), true, ..) => Some(Command::SelectAll),
            (Key::F4, _, true, _) => Some(if place == Place::Explorer {
                Command::Close
            } else {
                Command::ShutDown
            }),
            (Key::Backspace, ..) if place == Place::Explorer => Some(Command::Up),
            _ => None,
        };
        if let Some(command) = command {
            self.execute(command, place);
            self.ensure_visible();
            return true;
        }
        if key == Key::Apps || (key == Key::F10 && mods.shift) {
            self.open_menu(MenuOwner::Context(place), None, false);
            return true;
        }
        if place == Place::Explorer {
            if key == Key::Char(' ') && mods.alt {
                self.open_menu(MenuOwner::Window, None, true);
                return true;
            }
            if key == Key::F10 && !mods.shift {
                self.open_menu(MenuOwner::Bar(0), None, false);
                return true;
            }
            if let (Key::Char(ch), true) = (key, mods.alt) {
                if let Some(index) = BAR_MENUS.iter().position(|label| {
                    label
                        .to_ascii_lowercase()
                        .contains(&format!("&{}", ch.to_ascii_lowercase()))
                }) {
                    self.open_menu(MenuOwner::Bar(index), None, true);
                }
                return true;
            }
        }
        self.navigate(place, key, mods);
        true
    }

    pub(super) fn navigate(&mut self, place: Place, key: Key, mods: Mods) {
        let (count, current, page, column) = match place {
            Place::Desktop => (
                self.icons.len(),
                self.desktop_selected,
                self.rows_per_column(),
                self.rows_per_column(),
            ),
            Place::Explorer => {
                let e = self.explorer.as_ref().unwrap();
                (e.entries.len(), e.selected, self.visible_rows(e), 0)
            }
        };
        if count == 0 || mods.ctrl || mods.alt {
            return;
        }
        let last = count - 1;
        let at = current.unwrap_or(0);
        let target = match key {
            Key::Down => current.map_or(0, |i| (i + 1).min(last)),
            Key::Up => at.saturating_sub(1),
            Key::Right if column > 0 => current.map_or(0, |i| (i + column).min(last)),
            Key::Left if column > 0 => at.saturating_sub(column),
            Key::Home => 0,
            Key::End => last,
            Key::PageDown => (at + page).min(last),
            Key::PageUp => at.saturating_sub(page),
            Key::Char(ch) => {
                // The next name starting with the letter, without case or
                // accents (`fold`: "z" goes to "Żółw", "e" to "ÉCOLE").
                let typed = ch.to_string();
                let names: Vec<&str> = match place {
                    Place::Desktop => self.icons.iter().map(|i| i.label.as_str()).collect(),
                    Place::Explorer => self.explorer.as_ref().unwrap().entries.iter().map(|e| e.name.as_str()).collect(),
                };
                let found = (1..=count)
                    .map(|step| (at + step) % count)
                    .find(|&i| fold::starts_with(names[i], &typed).is_some());
                match found {
                    Some(index) => index,
                    None => return,
                }
            }
            _ => return,
        };
        match place {
            Place::Desktop => {
                self.desktop_selected = Some(target);
                self.desktop_marked.clear();
            }
            Place::Explorer => {
                if let Some(explorer) = self.explorer.as_mut() {
                    explorer.selected = Some(target);
                    explorer.marked.clear();
                }
                self.ensure_visible();
            }
        }
    }
}
