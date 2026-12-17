//! Files between the shell and programs: dragged out of the folder window
//! or off the desktop into a program, into another folder or onto the
//! desktop (#517); dropped on them from a program's drag (#517); copied
//! and pasted through the clipboard as Explorer puts them there (#518).
//!
//! Explorer's clipboard and drag formats: `CF_HDROP` (a DROPFILES block of
//! the full paths), the first file's name (`FileNameW`, `FileName`), and
//! `Preferred DropEffect` (a DWORD: DROPEFFECT_MOVE after Cut, COPY | LINK
//! after Copy), which a paste reads to move or copy.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::volume::{join, VolPath};
use super::*;
use crate::win32::clipboard::{ClipFormat, CF_HDROP};
use crate::win32::dragdrop::{self, ShellDrop, ShellPlaces, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE};

/// How far the pointer moves with the button down before a press on an
/// item becomes a drag (SM_CXDRAG, SM_CYDRAG).
const DRAG_DISTANCE: i32 = 4;

/// The clipboard format a paste reads to move or copy.
pub(super) const PREFERRED_DROP_EFFECT: &str = "Preferred DropEffect";

/// Items pressed in the folder window or on the desktop, perhaps being
/// dragged.
pub(super) struct FileDrag {
    pub from: (i32, i32),
    pub moving: bool,
    pub paths: Vec<VolPath>,
    /// A plain press on one of several selected items keeps them selected
    /// (to drag them all); without a drag, the release selects it alone.
    pub defer: Option<(Place, usize)>,
}

/// The MK_* key state of the modifiers held.
fn key_state(mods: Mods) -> u32 {
    let mut keys = 0;
    if mods.ctrl {
        keys |= dragdrop::MK_CONTROL;
    }
    if mods.shift {
        keys |= dragdrop::MK_SHIFT;
    }
    if mods.alt {
        keys |= dragdrop::MK_ALT;
    }
    keys
}

impl Shell {
    /// A plain left press on item `hit` of `place`: it may become a drag of
    /// what is selected. Returns whether the selection waits for the
    /// release (the item is one of several selected).
    pub(super) fn press_item(&mut self, place: Place, hit: usize, x: i32, y: i32) -> bool {
        let current = self.selected_indices(place);
        let keep = current.len() > 1 && current.contains(&hit) && !self.mods.ctrl && !self.mods.shift;
        let paths = if keep {
            self.selected_paths(place)
        } else {
            Vec::new()
        };
        self.file_drag = Some(FileDrag { from: (x, y), moving: false, paths, defer: keep.then_some((place, hit)) });
        keep
    }

    /// The paths a press is dragging (taken once the selection is made).
    pub(super) fn set_drag_paths(&mut self, place: Place) {
        let paths = self.selected_paths(place);
        if let Some(drag) = self.file_drag.as_mut().filter(|d| d.paths.is_empty()) {
            drag.paths = paths;
        }
        if self.file_drag.as_ref().is_some_and(|d| d.paths.is_empty()) {
            self.file_drag = None;
        }
    }

    /// The pointer moved with items pressed: Some(whether the screen
    /// changed) while they are being dragged.
    pub(super) fn file_drag_move(&mut self, x: i32, y: i32) -> Option<bool> {
        let drag = self.file_drag.as_mut()?;
        if !drag.moving && ((x - drag.from.0).abs() > DRAG_DISTANCE || (y - drag.from.1).abs() > DRAG_DISTANCE) {
            drag.moving = true;
        }
        drag.moving.then_some(true)
    }

    /// The button came up with items pressed: whether that ended a drag
    /// (dropped where it is).
    pub(super) fn file_drag_up(&mut self, x: i32, y: i32, program_hit: bool) -> bool {
        let Some(drag) = self.file_drag.take() else { return false };
        if !drag.moving {
            if let Some((place, hit)) = drag.defer {
                self.click_select(place, Some(hit), Button::Left);
            }
            return false;
        }
        if y >= self.screen.1 - TASKBAR_HEIGHT {
            return true;
        }
        let keys = key_state(self.mods);
        // Over a program's window: its drop target (or WM_DROPFILES) gets
        // the files, in its process (the desktop sends them).
        if program_hit && self.shell_window_at(x, y, program_hit).is_none() {
            if let Some(volume) = &self.volume {
                let paths = drag.paths.iter().map(|p| volume.guest_path(p)).collect();
                self.file_drops.push(((x, y), keys, paths));
            }
            return true;
        }
        let Some(dir) = self.drop_dir_at(x, y, program_hit) else { return true };
        // Onto one of the items dragged: nothing.
        if drag.paths.iter().any(|p| same_path(p, &dir)) {
            return true;
        }
        match dragdrop::shell_effect(keys, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK) {
            DROPEFFECT_MOVE => {
                self.transfer(&drag.paths, true, dir, None);
            }
            DROPEFFECT_COPY => {
                self.transfer(&drag.paths, false, dir, None);
            }
            _ => {}
        }
        true
    }

    /// The pointer while the shell drags files: OLE's drag cursors for
    /// what a drop there would do. None when not dragging.
    pub fn drag_cursor(&self, x: i32, y: i32, program_hit: bool) -> Option<Shape> {
        let drag = self.file_drag.as_ref().filter(|d| d.moving)?;
        if y >= self.screen.1 - TASKBAR_HEIGHT {
            return Some(Shape::No);
        }
        if program_hit && self.shell_window_at(x, y, program_hit).is_none() {
            return Some(Shape::DragCopy);
        }
        let Some(dir) = self.drop_dir_at(x, y, program_hit) else { return Some(Shape::No) };
        let effect = dragdrop::shell_effect(key_state(self.mods), DROPEFFECT_COPY | DROPEFFECT_MOVE);
        let nothing = drag.paths.iter().any(|p| same_path(p, &dir) || (effect == DROPEFFECT_MOVE && p.len() == dir.len() + 1 && same_path(&p[..dir.len()], &dir)));
        Some(if nothing { Shape::No } else { dragdrop::cursor_for(effect) })
    }

    /// The files dropped on programs' windows since the desktop last
    /// looked: where (the screen), the key state, their paths.
    pub fn take_file_drops(&mut self) -> Vec<((i32, i32), u32, Vec<String>)> {
        std::mem::take(&mut self.file_drops)
    }

    /// The folder a drop at (x, y) goes into: the folder under the pointer
    /// in the folder window (else the folder it shows), a folder's icon on
    /// the desktop (else the desktop's folder). None over a program, the
    /// taskbar, Settings, or inside a ZIP file.
    pub(super) fn drop_dir_at(&self, x: i32, y: i32, program_hit: bool) -> Option<VolPath> {
        if y >= self.screen.1 - TASKBAR_HEIGHT || !self.writable() {
            return None;
        }
        match self.shell_window_at(x, y, program_hit) {
            Some(ShellWindow::Explorer) => {
                if self.zip_view().is_some() {
                    return None;
                }
                let e = self.explorer.as_ref()?;
                let rows = self.rows_rect(e);
                if rows.contains(x, y) {
                    let index = e.scroll + ((y - rows.top) / ROW_HEIGHT) as usize;
                    if let Some(entry) = e.entries.get(index).filter(|entry| entry.is_dir) {
                        return Some(join(&e.path, &entry.name));
                    }
                }
                Some(e.path.clone())
            }
            Some(ShellWindow::Settings) => None,
            None if program_hit => None,
            None => {
                let onto = (0..self.icons.len()).find(|&i| self.icon_hit(i).contains(x, y)).and_then(|i| match &self.icons[i].target {
                    Target::Path(path) if self.icons[i].is_dir => Some(path.clone()),
                    _ => None,
                });
                onto.or_else(|| self.desktop_dir())
            }
        }
    }

    /// The shell's parts of the screen, for a program's drag: what is in
    /// front of the programs and behind them, and whether each takes
    /// files.
    pub fn drop_places(&self) -> ShellPlaces {
        let (width, height) = self.screen;
        let mut over = vec![(Rect::new(0, height - TASKBAR_HEIGHT, width, height), false)];
        if let Some(dialog) = &self.dialog {
            over.push((dialog.rect, false));
        }
        if let Some(window) = &self.taskmgr {
            over.push((window.rect, false));
        }
        let explorer = self.explorer.as_ref().filter(|e| !e.minimized).map(|e| (e.rect, self.zip_view().is_none() && self.writable()));
        let settings = self.settings.as_ref().map(|w| (w.rect, false));
        let mut under = Vec::new();
        match self.focus {
            Focus::Explorer => over.extend(explorer),
            Focus::Settings => over.extend(settings),
            _ => {}
        }
        let stacked = if self.settings_over_explorer { [settings, explorer] } else { [explorer, settings] };
        for place in stacked.into_iter().flatten() {
            if !over.contains(&place) {
                under.push(place);
            }
        }
        ShellPlaces { over, under, desktop: !self.secure_shown() && self.desktop_dir().is_some() }
    }

    /// A program's drag dropped on the folder window or the desktop: its
    /// files moved or copied there, as the drop's effect says. Whether
    /// the screen changed.
    pub fn drop_from_program(&mut self, drop: &ShellDrop) -> bool {
        let paths = self.existing_paths(&dragdrop::files_of(&drop.entries));
        if paths.is_empty() {
            return false;
        }
        let Some(dir) = self.drop_dir_at(drop.at.0, drop.at.1, false) else { return false };
        match drop.effect {
            DROPEFFECT_MOVE => self.transfer(&paths, true, dir, None),
            DROPEFFECT_COPY => self.transfer(&paths, false, dir, None),
            _ => return false,
        };
        true
    }

    /// The volume's paths of files named by their Windows paths, those
    /// that are there.
    fn existing_paths(&self, names: &[String]) -> Vec<VolPath> {
        let Some(volume) = &self.volume else { return Vec::new() };
        names.iter().map(|name| volume.canonical(&volume::from_guest(name))).filter(|path| !path.is_empty() && volume.exists(path)).collect()
    }

    /// Move (`cut`) or copy `paths` into `dir`, each by its name (a copy
    /// into its own folder as "name - Copy"); `elevate`: a refusal asks
    /// for an administrator and pastes again in that place. Whether all
    /// of them went.
    pub(super) fn transfer(&mut self, paths: &[VolPath], cut: bool, dir: VolPath, elevate: Option<Place>) -> bool {
        let Some(volume) = self.volume.clone() else { return false };
        let mut done = true;
        for source in paths {
            let name = source.last().cloned().unwrap_or_default();
            let target = join(&dir, &name);
            let denied = |shell: &mut Shell, path: &[String], op: FileOp| match elevate {
                Some(place) => shell.denied_elevating(path, op, Elevated::Paste(place)),
                None => shell.denied(path, op),
            };
            if denied(self, &target, FileOp::Write) || (cut && denied(self, source, FileOp::Delete)) {
                done = false;
                break;
            }
            let same_dir = source.len() == dir.len() + 1 && same_path(&source[..dir.len()], &dir);
            if cut && same_dir {
                continue;
            }
            // A folder into itself.
            if dir.len() >= source.len() && same_path(&dir[..source.len()], source) {
                self.message(if cut { "Error Moving File or Folder" } else { "Error Copying File or Folder" }, &format!("Cannot {} {name}: the destination folder is a subfolder of the source folder.", if cut { "move" } else { "copy" }));
                done = false;
                break;
            }
            let result = if cut {
                if volume.exists(&target) {
                    Err(format!("Cannot move {name}: a file with that name already exists in the destination folder."))
                } else {
                    volume.move_to(source, &target)
                }
            } else {
                let copy = volume.copy_name(&dir, &name);
                volume.copy(source, &join(&dir, &copy))
            };
            if let Err(error) = result {
                done = false;
                self.message(if cut { "Error Moving File" } else { "Error Copying File" }, &error);
                break;
            }
        }
        self.refresh();
        done
    }

    // ── The clipboard ────────────────────────────────────────────────────

    /// Cut or Copy in the folder window or on the desktop: the files on
    /// the session's clipboard as Explorer puts them there (programs paste
    /// them; a paste here moves them after Cut). Items inside a ZIP file
    /// are the shell's own to paste (extracted).
    pub(super) fn publish_files(&mut self, paths: &[VolPath], cut: bool, in_zip: bool) {
        let clipboard = super::clipboard();
        if in_zip {
            self.clip_sequence = clipboard.with(|c| c.sequence);
            return;
        }
        let Some(volume) = &self.volume else { return };
        let names: Vec<String> = paths.iter().map(|p| volume.guest_path(p)).collect();
        self.clip_sequence = clipboard.replace_from_shell(clipboard_entries(&names, cut));
    }

    /// Whether the clipboard still holds the shell's own Cut or Copy.
    pub(super) fn clip_is_ours(&self) -> bool {
        self.clip.is_some() && super::clipboard().with(|c| c.sequence) == self.clip_sequence
    }

    /// Files on the clipboard a program (or the shell) put there, and
    /// whether they were cut.
    pub(super) fn clipboard_files(&self) -> Option<(Vec<VolPath>, bool)> {
        let (names, cut) = super::clipboard().with(|c| clipboard_files_of(&c.entries))?;
        let paths = self.existing_paths(&names);
        (!paths.is_empty()).then_some((paths, cut))
    }

    /// Whether Paste has anything to paste.
    pub(super) fn can_paste(&self) -> bool {
        self.clip_is_ours() || super::clipboard().with(|c| c.entries.iter().any(|(f, _)| *f == ClipFormat::Standard(CF_HDROP)))
    }

    /// The clipboard's files pasted into `dir`: moved after Cut (and then
    /// the clipboard emptied, as Explorer does), copied otherwise.
    pub(super) fn paste_files(&mut self, place: Place, dir: VolPath) {
        let Some((paths, cut)) = self.clipboard_files() else { return };
        if self.transfer(&paths, cut, dir, Some(place)) && cut {
            self.clip = None;
            self.clip_sequence = super::clipboard().replace_from_shell(Vec::new());
        }
    }
}

/// What Cut or Copy of files (Windows paths) puts on the clipboard.
pub(super) fn clipboard_entries(names: &[String], cut: bool) -> Vec<(ClipFormat, Vec<u8>)> {
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut entries = dragdrop::file_entries(&refs);
    let effect = if cut { DROPEFFECT_MOVE } else { DROPEFFECT_COPY | DROPEFFECT_LINK };
    entries.push((ClipFormat::Named(PREFERRED_DROP_EFFECT.into()), effect.to_le_bytes().to_vec()));
    entries
}

/// The files of clipboard contents (CF_HDROP) and whether they were cut:
/// a `Preferred DropEffect` of move without copy, as Explorer reads it.
pub(super) fn clipboard_files_of(entries: &[(ClipFormat, Vec<u8>)]) -> Option<(Vec<String>, bool)> {
    let names = dragdrop::files_of(entries);
    if names.is_empty() {
        return None;
    }
    let effect = entries
        .iter()
        .find(|(f, _)| *f == ClipFormat::Named(PREFERRED_DROP_EFFECT.into()))
        .and_then(|(_, bytes)| bytes.get(..4))
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .unwrap_or(DROPEFFECT_COPY);
    Some((names, effect & DROPEFFECT_MOVE != 0 && effect & DROPEFFECT_COPY == 0))
}

/// Whether two paths name the same item (names compare without case).
fn same_path(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.eq_ignore_ascii_case(y))
}
