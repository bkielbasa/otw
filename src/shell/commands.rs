//! Selecting in folder windows and the commands on what is selected.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

impl Shell {
    // ── Selection and commands ───────────────────────────────────────────

    pub(super) fn place_dir(&self, place: Place) -> Option<VolPath> {
        match place {
            Place::Desktop => self.desktop_dir(),
            Place::Explorer => self.explorer.as_ref().map(|e| e.path.clone()),
        }
    }

    pub(super) fn selection(&self, place: Place) -> Option<Target> {
        match place {
            Place::Desktop => self
                .desktop_selected
                .and_then(|i| self.icons.get(i))
                .map(|icon| icon.target.clone()),
            Place::Explorer => {
                let explorer = self.explorer.as_ref()?;
                let entry = explorer.entries.get(explorer.selected?)?;
                Some(Target::Path(join(&explorer.path, &entry.name)))
            }
        }
    }

    pub(super) fn selected_path(&self, place: Place) -> Option<VolPath> {
        match self.selection(place)? {
            Target::Path(path) => Some(path),
            Target::Computer => None,
        }
    }

    /// Every selected item's index (one, or several picked with Ctrl and
    /// Shift), in order.
    pub(super) fn selected_indices(&self, place: Place) -> Vec<usize> {
        let (selected, marked) = match place {
            Place::Desktop => (self.desktop_selected, &self.desktop_marked),
            Place::Explorer => match &self.explorer {
                Some(e) => (e.selected, &e.marked),
                None => return Vec::new(),
            },
        };
        if marked.is_empty() {
            return selected.into_iter().collect();
        }
        let mut all = marked.clone();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// The paths of everything selected (My Computer left out).
    pub(super) fn selected_paths(&self, place: Place) -> Vec<VolPath> {
        self.selected_indices(place)
            .into_iter()
            .filter_map(|i| match place {
                Place::Desktop => match &self.icons.get(i)?.target {
                    Target::Path(path) => Some(path.clone()),
                    Target::Computer => None,
                },
                Place::Explorer => {
                    let e = self.explorer.as_ref()?;
                    Some(join(&e.path, &e.entries.get(i)?.name))
                }
            })
            .collect()
    }

    /// A click on an item, with the modifier keys held: Ctrl adds or
    /// takes it away, Shift takes the run from the last one, a plain click
    /// selects only it. A right-click on a selected item keeps the
    /// selection.
    pub(super) fn click_select(&mut self, place: Place, hit: Option<usize>, button: Button) {
        let current = self.selected_indices(place);
        let (ctrl, shift) = (self.mods.ctrl, self.mods.shift);
        let (selected, marked) = match place {
            Place::Desktop => (&mut self.desktop_selected, &mut self.desktop_marked),
            Place::Explorer => match self.explorer.as_mut() {
                Some(e) => (&mut e.selected, &mut e.marked),
                None => return,
            },
        };
        match hit {
            Some(index) if button == Button::Right && current.contains(&index) => *selected = Some(index),
            Some(index) if ctrl => {
                let mut set = current;
                if let Some(at) = set.iter().position(|&i| i == index) {
                    set.remove(at);
                    *selected = set.last().copied();
                } else {
                    set.push(index);
                    *selected = Some(index);
                }
                *marked = if set.len() > 1 { set } else { Vec::new() };
            }
            Some(index) if shift && selected.is_some() => {
                let anchor = selected.expect("checked");
                let (low, high) = (anchor.min(index), anchor.max(index));
                *marked = if high > low { (low..=high).collect() } else { Vec::new() };
                *selected = Some(index);
            }
            _ => {
                marked.clear();
                *selected = hit;
            }
        }
    }

    /// Select everything in a place (Ctrl+A).
    pub(super) fn select_all(&mut self, place: Place) {
        let count = match place {
            Place::Desktop => self.icons.len(),
            Place::Explorer => self.explorer.as_ref().map_or(0, |e| e.entries.len()),
        };
        let all: Vec<usize> = if count > 1 { (0..count).collect() } else { Vec::new() };
        match place {
            Place::Desktop => {
                self.desktop_marked = all;
                self.desktop_selected = self.desktop_selected.or((count > 0).then_some(0));
            }
            Place::Explorer => {
                if let Some(e) = self.explorer.as_mut() {
                    e.marked = all;
                    e.selected = e.selected.or((count > 0).then_some(0));
                }
            }
        }
    }

    pub(super) fn writable(&self) -> bool {
        self.volume.as_ref().is_some_and(Volume::writable)
    }

    pub(super) fn select_name(&mut self, place: Place, name: &str) -> Option<usize> {
        match place {
            Place::Desktop => {
                let index = self.icons.iter().position(|icon| matches!(&icon.target, Target::Path(p) if p.last().is_some_and(|n| n == name)))?;
                self.desktop_selected = Some(index);
                self.desktop_marked.clear();
                Some(index)
            }
            Place::Explorer => {
                let explorer = self.explorer.as_mut()?;
                let index = explorer.entries.iter().position(|e| e.name == name)?;
                explorer.selected = Some(index);
                explorer.marked.clear();
                Some(index)
            }
        }
    }

    pub(super) fn create(&mut self, place: Place, folder: bool) {
        let (Some(volume), Some(dir)) = (self.volume.clone(), self.place_dir(place)) else {
            return;
        };
        let name = if folder {
            volume.unique_name(&dir, "New Folder", "")
        } else {
            volume.unique_name(&dir, "New Text Document", "txt")
        };
        let op = if folder { FileOp::CreateFolder } else { FileOp::Write };
        if self.denied_elevating(&join(&dir, &name), op, Elevated::Create { place, folder }) {
            return;
        }
        let result = if folder {
            volume.create_dir(&join(&dir, &name))
        } else {
            volume.write(&join(&dir, &name), b"")
        };
        if let Err(error) = result {
            return self.message(
                "Error Creating File",
                &format!("Unable to create '{name}': {error}"),
            );
        }
        self.refresh();
        if self.select_name(place, &name).is_some() {
            self.ensure_visible();
            // Renaming it goes on with the user's own rights: an elevated
            // folder keeps its name.
            if self.acting.is_none() {
                self.begin_rename(place);
            }
        }
    }

    pub(super) fn begin_rename(&mut self, place: Place) {
        if !self.place_writable(place) {
            return;
        }
        let Some(path) = self.selected_path(place) else {
            return;
        };
        let index = match place {
            Place::Desktop => self.desktop_selected,
            Place::Explorer => self.explorer.as_ref().and_then(|e| e.selected),
        };
        let Some(index) = index else {
            return;
        };
        let name = path.last().cloned().unwrap_or_default();
        let shown = if place == Place::Desktop && extension(&name) == "LNK" {
            stem(&name).to_string()
        } else {
            name
        };
        self.rename = Some(Rename {
            place,
            index,
            path,
            edit: Edit::new(&shown, true),
        });
    }

    pub(super) fn commit_rename(&mut self) {
        let Some(rename) = self.rename.take() else {
            return;
        };
        let Some(volume) = self.volume.clone() else {
            return;
        };
        let old = rename.path.last().cloned().unwrap_or_default();
        let mut new = rename.edit.text.trim().to_string();
        if rename.place == Place::Desktop && extension(&old) == "LNK" {
            new.push_str(".lnk");
        }
        if new == old {
            return;
        }
        let mut target = rename.path.clone();
        if let Some(last) = target.last_mut() {
            *last = new.clone();
        }
        if self.denied(&rename.path, FileOp::Delete) || self.denied(&target, FileOp::Write) {
            return;
        }
        match volume.rename(&rename.path, &new) {
            Ok(target) => {
                self.refresh();
                if let Some(name) = target.last() {
                    self.select_name(rename.place, name);
                }
            }
            Err(error) => self.message("Error Renaming File", &error),
        }
    }

    /// Delete what the user agreed to: to the Recycle Bin when it can go
    /// there (#586), else for good.
    pub(super) fn delete_confirmed(&mut self, path: VolPath) {
        if self.denied_elevating(&path, FileOp::Delete, Elevated::Delete(path.clone())) {
            return;
        }
        if self.goes_to_bin(&path) {
            match self.recycle(&path) {
                Ok(key) => self.bin.last.push(key),
                Err(error) => {
                    let name = path.last().cloned().unwrap_or_default();
                    self.message("Error Deleting File", &format!("Cannot move {name} to the Recycle Bin: {error}"));
                }
            }
            return self.refresh();
        }
        self.delete_forever(path);
    }

    /// Delete for good (Shift+Delete; another drive).
    pub(super) fn delete_forever(&mut self, path: VolPath) {
        if self.denied_elevating(&path, FileOp::Delete, Elevated::DeleteForever(path.clone())) {
            return;
        }
        if let Some(volume) = self.volume.clone() {
            if let Err(error) = volume.delete(&path) {
                self.message(
                    "Error Deleting File",
                    &format!(
                        "Cannot delete {}: {error}",
                        path.last().cloned().unwrap_or_default()
                    ),
                );
            }
        }
        self.refresh();
    }

    /// Delete the selection, asked first: to the Recycle Bin (#586), or
    /// for good (`forever`: Shift+Delete, or what cannot go to the bin:
    /// another drive).
    pub(super) fn ask_delete(&mut self, place: Place, forever: bool) {
        if !self.writable() {
            return;
        }
        let paths = self.selected_paths(place);
        let Some(first) = paths.first().cloned() else { return };
        let to_bin = !forever && paths.iter().all(|p| self.goes_to_bin(p));
        if paths.len() > 1 {
            let n = paths.len();
            let (title, text) = if to_bin {
                ("Delete Multiple Items", format!("Are you sure you want to move these {n} items to the Recycle Bin?"))
            } else {
                ("Confirm Multiple File Delete", format!("Are you sure you want to permanently delete these {n} items?"))
            };
            let confirmed = if to_bin { Confirmed::DeleteAll(paths) } else { Confirmed::DeleteForever(paths) };
            self.dialog = Some(self.make_dialog(title, &text, DialogKind::Confirm(confirmed)));
            return;
        }
        self.ask_delete_file(first, forever);
    }

    /// Ask before deleting `first` (to the Recycle Bin unless `forever`
    /// or it cannot go there), as the folder window asks.
    pub(super) fn ask_delete_file(&mut self, first: VolPath, forever: bool) {
        if !self.writable() {
            return;
        }
        let to_bin = !forever && self.goes_to_bin(&first);
        let name = first.last().cloned().unwrap_or_default();
        let folder = self.volume.as_ref().is_some_and(|v| v.is_dir(&first));
        let (title, text) = match (folder, to_bin) {
            (true, true) => ("Delete Folder", format!("Are you sure you want to move the folder '{name}' and all its contents to the Recycle Bin?")),
            (false, true) => ("Delete File", format!("Are you sure you want to move '{name}' to the Recycle Bin?")),
            (true, false) => ("Confirm Folder Delete", format!("Are you sure you want to permanently delete the folder '{name}' and all its contents?")),
            (false, false) => ("Confirm File Delete", format!("Are you sure you want to permanently delete '{name}'?")),
        };
        let confirmed = if to_bin { Confirmed::Delete(first) } else { Confirmed::DeleteForever(vec![first]) };
        self.dialog = Some(self.make_dialog(title, &text, DialogKind::Confirm(confirmed)));
    }

    /// Paste: the shell's own Cut or Copy while the clipboard still holds
    /// it (items of a ZIP file extracted), else the files a program put on
    /// the clipboard (#518).
    pub(super) fn paste(&mut self, place: Place) {
        if !self.place_writable(place) {
            return;
        }
        let Some(dir) = self.place_dir(place) else {
            return;
        };
        if !self.clip_is_ours() {
            return self.paste_files(dir);
        }
        // Copied from inside a ZIP file: extracted here.
        if let Some(Clip { paths, zip: Some(zip), .. }) = &self.clip {
            let (zip, paths) = (zip.clone(), paths.clone());
            return self.extract_items(zip, &paths, dir);
        }
        let Some(clip) = &self.clip else {
            return;
        };
        // Moved: the clipboard no longer offers them (as Explorer), once
        // they all went.
        let done = if clip.cut { conflict::Done::EmptyClipboard } else { conflict::Done::Nothing };
        let sources = clip.paths.iter().cloned().map(dragfiles::Incoming::Path).collect();
        self.transfer(dragfiles::Transfer { sources, cut: clip.cut, dir, done, drop: None });
    }

    pub(super) fn properties(&mut self, place: Place) {
        let Some(volume) = self.volume.clone() else {
            return;
        };
        match self.selection(place) {
            Some(Target::Computer) | None if place == Place::Desktop => {
                let text = format!(
                    "Drive C: {}\nFolders: \\WINDOWS, \\My Documents",
                    volume.label()
                );
                self.message("My Computer", &text);
            }
            Some(Target::Path(path)) => {
                let Some(entry) = volume.entry(&path) else {
                    return;
                };
                let location = volume.guest_path(&path[..path.len() - 1]);
                let mut text = format!(
                    "{}\nType: {}\nLocation: {location}",
                    entry.name,
                    type_name(&entry)
                );
                if !entry.is_dir {
                    text.push_str(&format!(
                        "\nSize: {} ({} bytes)",
                        size_text(entry.size),
                        entry.size
                    ));
                } else {
                    let count = volume.list(&path).map(|e| e.len()).unwrap_or(0);
                    text.push_str(&format!("\nContains: {count} object(s)"));
                }
                if let Some((target, arguments)) = (extension(&entry.name) == "LNK")
                    .then(|| self.resolve_link(&path))
                    .flatten()
                {
                    text.push_str(&format!(
                        "\nTarget: {} {arguments}",
                        volume.guest_path(&target)
                    ));
                }
                self.message(&format!("{} Properties", entry.name), &text);
            }
            _ => {
                let dir = self.place_dir(place).unwrap_or_default();
                let count = volume.list(&dir).map(|e| e.len()).unwrap_or(0);
                self.message(
                    "Properties",
                    &format!("{}\nContains: {count} object(s)", volume.guest_path(&dir)),
                );
            }
        }
    }

    pub(super) fn execute(&mut self, command: Command, place: Place) {
        // Inside a ZIP file nothing changes: only opening, copying and
        // extracting.
        let in_zip = place == Place::Explorer && self.zip_view().is_some();
        if in_zip && matches!(command, Command::NewFolder | Command::NewTextDocument | Command::Delete | Command::Rename | Command::Cut | Command::Paste | Command::PasteShortcut | Command::Properties | Command::CompressZip) {
            return;
        }
        match command {
            Command::Field(command) => self.field_command(command),
            Command::Dock(action) => self.dock_action(action),
            Command::Open(path) => self.open_path(path, 0),
            Command::Explore(path) => self.explore(path),
            Command::OpenSelection if in_zip => self.open_in_zip(),
            Command::OpenSelection => match self.selection(place) {
                Some(Target::Computer) => self.explore(self.volume.as_ref().map(Volume::computer).unwrap_or_default()),
                Some(Target::Path(path)) => self.open_path(path, 0),
                None => {}
            },
            Command::NewFolder => self.create(place, true),
            Command::NewTextDocument => self.create(place, false),
            Command::Delete => self.ask_delete(place, false),
            Command::Rename => self.begin_rename(place),
            Command::Cut | Command::Copy => {
                let paths = self.selected_paths(place);
                if !paths.is_empty() {
                    let zip = if in_zip { self.zip_view().map(|(zip, _)| zip) } else { None };
                    // On the session's clipboard too, for programs (#518).
                    self.publish_files(&paths, command == Command::Cut, zip.is_some());
                    self.clip = Some(Clip { paths, cut: command == Command::Cut, zip });
                }
            }
            Command::Paste => self.paste(place),
            Command::PasteShortcut => self.paste_shortcuts(place),
            Command::Properties => self.properties(place),
            Command::Refresh => self.refresh(),
            Command::SelectAll => self.select_all(place),
            Command::CompressZip => self.compress(self.selected_paths(place)),
            Command::ExtractAll(zip) => self.extract_dialog(zip),
            Command::ExtractHere(zip) => {
                let dest = zip[..zip.len().saturating_sub(1)].to_vec();
                self.extract(ExtractRequest { zip, pick: None, dest, after: After::Refresh });
            }
            Command::Up if in_zip => {
                if let Some((zip, mut inner)) = self.zip_view() {
                    match inner.pop() {
                        Some(child) => {
                            self.explore_zip(zip, inner);
                            self.select_name(Place::Explorer, &child);
                        }
                        None => {
                            let name = zip.last().cloned().unwrap_or_default();
                            self.explore(zip[..zip.len() - 1].to_vec());
                            self.select_name(Place::Explorer, &name);
                        }
                    }
                    self.ensure_visible();
                }
            }
            Command::Up => {
                if let Some(explorer) = &self.explorer {
                    if let Some(parent) = self.volume.as_ref().and_then(|v| v.parent(&explorer.path)) {
                        let child = self.volume.as_ref().map(|v| v.name_in_parent(&explorer.path)).unwrap_or_default();
                        self.explore(parent);
                        self.select_name(Place::Explorer, &child);
                        self.ensure_visible();
                    }
                }
            }
            Command::Close => {
                self.explorer = None;
                self.leave_shell_window();
            }
            Command::Minimize => {
                if let Some(explorer) = self.explorer.as_mut() {
                    explorer.minimized = true;
                    self.minimize_shell_window();
                }
            }
            Command::Maximize => {
                let full = Rect::new(0, 0, self.screen.0, self.screen.1 - taskbar_height());
                if let Some(explorer) = self.explorer.as_mut() {
                    if explorer.restore.is_none() {
                        explorer.restore = Some(explorer.rect);
                        explorer.rect = full;
                    }
                    explorer.minimized = false;
                    self.focus_explorer();
                }
                self.ensure_visible();
            }
            Command::Restore => {
                if let Some(explorer) = self.explorer.as_mut() {
                    if explorer.minimized {
                        explorer.minimized = false;
                    } else if let Some(rect) = explorer.restore.take() {
                        explorer.rect = rect;
                    }
                    self.focus_explorer();
                }
                self.ensure_visible();
            }
            Command::RunText(text) => self.run_command(&text, false),
            Command::Run => {
                let dialog = self.make_dialog(
                    "Run",
                    "Type the name of a program, folder, or document, and it will be opened for you.",
                    DialogKind::Run(run::RunBox::new(run::history(&self.user_hkcu()), run::app_names(&self.user_hkcu()))),
                );
                self.dialog = Some(dialog);
            }
            Command::Firewall => self.open_firewall(),
            Command::Users => self.open_users(),
            Command::Settings(None) => self.open_settings_home(),
            Command::Settings(Some(section)) => self.open_settings(section),
            Command::AppsTab(tab) => {
                self.open_settings(settings::Section::Apps);
                if let Some(page) = self.apps_page() {
                    page.tab = tab;
                }
            }
            Command::SetWallpaper(path) => self.set_wallpaper_picture(&path),
            Command::RunAsAdmin(path) => self.run_as_admin(path),
            Command::TaskManager => self.open_task_manager(),
            Command::GetStarted => self.open_get_started(),
            Command::OpenWith(path, prog_id) => self.open_with(path, &prog_id),
            Command::ChooseProgram(path) => self.ask_open_with_path(&path),
            Command::ChooseDefault(ext) => self.choose_default(&ext),
            Command::Lock => self.lock(),
            Command::LogOff => self.request_log_off(),
            Command::ShutDown => {
                // Programs still running are asked to close as it shuts
                // down (and can hold it up).
                let text = if self.running.is_empty() {
                    String::from("Are you sure you want to shut down the computer?")
                } else {
                    format!("Are you sure you want to shut down the computer? These programs will be asked to close: {}.", self.running.join(", "))
                };
                let dialog = self.make_dialog("Shut Down", &text, DialogKind::Confirm(Confirmed::ShutDown));
                self.dialog = Some(dialog);
            }
            Command::Sleep => self.sleep = true,
            Command::Restart => self.ask_restart(),
            Command::About => self.message(
                "About OTW Desktop",
                "OTW Desktop\nA Windows 95 style shell for the OTW virtual machine. Programs run on the genuine Win32 binaries; files live on drive C:.",
            ),
        }
    }
}
