//! Files between the shell and programs: dragged out of the folder window
//! or off the desktop into a program, into another folder or onto the
//! desktop (#517); dropped on them from a program's drag (#517); copied
//! and pasted through the clipboard as Explorer puts them there (#518).
//!
//! Explorer's clipboard and drag formats: `CF_HDROP` (a DROPFILES block of
//! the full paths), the first file's name (`FileNameW`, `FileName`), and
//! `Preferred DropEffect` (a DWORD: DROPEFFECT_MOVE after Cut, COPY | LINK
//! after Copy), which a paste reads to move or copy.
//!
//! A program's drag that carries no files the shell saves as files
//! (#662): files that are not on a disk (`FileGroupDescriptorW` and each
//! one's `FileContents`: a picture or a link dragged out of a browser), a
//! picture as a PNG file, text as a text file. Files in the way ask
//! "Replace or Skip Files" ([`super::conflict`], #664), and a folder the
//! user may not change offers to go on as an administrator.
//!
//! While the shell drags files over a program, the program's drop target
//! says what it would do, and the pointer shows it (#665,
//! [`dragdrop::Outgoing`]).
//!
//! The drag and the clipboard also carry the items' ID lists (`Shell
//! IDList Array`, #663), which programs resolve with
//! `SHGetPathFromIDList` or `SHBindToParent`. A link drop (Alt, or
//! Ctrl+Shift, held; or a source that allows only linking) makes
//! shortcuts where it lands, named as Windows 10's Explorer names them:
//! `X - Shortcut.lnk` ([`shortcut_stem`]); so does Paste shortcut, of
//! files copied (#705).
//!
//! Esc ends the drag with nothing dropped, as Explorer's drag loop does
//! (#704): the program it was over hears DragLeave, the pointer is the
//! usual one again, and the button's release does nothing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::conflict::{Ask, Done, Facts, Item, Operation, Resolution, Source};
use super::volume::{join, VolPath};
use super::*;
use crate::win32::clipboard::{ClipFormat, CF_HDROP};
use crate::win32::dragdrop::{self, Outgoing, ShellDrop, ShellPlaces, ShellTakes, Wire, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE};

/// How far the pointer moves with the button down before a press on an
/// item becomes a drag (SM_CXDRAG, SM_CYDRAG).
const DRAG_DISTANCE: i32 = 4;

/// The clipboard format a paste reads to move or copy.
pub(super) const PREFERRED_DROP_EFFECT: &str = "Preferred DropEffect";

/// Items pressed in the folder window or on the desktop, perhaps being
/// dragged.
pub(super) struct FileDrag {
    pub from: (i32, i32),
    /// Where the pointer is.
    pub at: (i32, i32),
    pub moving: bool,
    pub paths: Vec<VolPath>,
    /// A press on a selected item keeps the selection (to drag it all):
    /// without a drag, the release selects the item alone (a plain press
    /// on one of several) or, with Ctrl (the bool), takes it out of the
    /// selection, as Explorer does (#682).
    pub defer: Option<(Place, usize, bool)>,
    /// The drag as programs' windows hear it (#665).
    pub out: Option<Outgoing>,
    /// Esc ended the drag (#704): the button's release does nothing.
    pub cancelled: bool,
}

/// Files the shell's drag let go of over a program's window, for the
/// desktop to hand over; or (no paths) the drag ended elsewhere and the
/// program it was over hears DragLeave.
pub struct FileDrop {
    pub at: (i32, i32),
    pub keys: u32,
    pub paths: Vec<String>,
    pub out: Option<Outgoing>,
}

impl FileDrop {
    /// Hand the files to the program window `under` the drop (top-level:
    /// (pid, hwnd)): the target that heard the drag drops them, else they
    /// arrive at once (DragEnter, DragOver and Drop, or WM_DROPFILES).
    /// Whether the program was given them.
    pub fn deliver(self, wire: &mut dyn Wire, under: Option<(u32, u32)>) -> bool {
        let FileDrop { at, keys, paths, out } = self;
        if paths.is_empty() {
            if let Some(mut out) = out {
                out.leave(wire, at, keys);
            }
            return false;
        }
        if let Some(out) = out.filter(|o| o.target().is_some()) {
            return out.drop(wire, at, keys);
        }
        let Some((pid, hwnd)) = under else { return false };
        let names: Vec<&str> = paths.iter().map(String::as_str).collect();
        let payload = dragdrop::Payload { session: 0, at, keys, allowed: DROP_ALLOWED, entries: dragdrop::file_entries(&names) };
        wire.send(pid, hwnd, dragdrop::DROP_FILES, &payload, false);
        true
    }
}

/// What the shell's drag of files allows a program to do with them.
const DROP_ALLOWED: u32 = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;

/// A copy or move asked for: what, and into which folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Transfer {
    pub sources: Vec<Incoming>,
    pub cut: bool,
    pub dir: VolPath,
    pub done: Done,
    /// The program's drop it is (`ShellDrop::id`): its source waits until
    /// the shell is done with it.
    pub drop: Option<u64>,
}

/// What goes into the folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Incoming {
    /// A file or folder on the volume.
    Path(VolPath),
    /// A file a program dropped: its name (perhaps under folders,
    /// `a\b.txt`), its bytes, when it was written (Unix microseconds).
    File { name: String, bytes: Vec<u8>, written: Option<i64> },
    /// A folder a program dropped.
    Folder(String),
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
    /// A left press on item `hit` of `place`: it may become a drag of
    /// what is selected. Returns whether the selection waits for the
    /// release: a plain press on one of several selected items, or a
    /// Ctrl press on a selected one (a Ctrl+drag copies the selection
    /// with it; only a Ctrl+click without a drag deselects it, #682).
    pub(super) fn press_item(&mut self, place: Place, hit: usize, x: i32, y: i32) -> bool {
        let current = self.selected_indices(place);
        let ctrl = self.mods.ctrl;
        let keep = current.contains(&hit) && !self.mods.shift && (ctrl || current.len() > 1);
        let paths = if keep {
            self.selected_paths(place)
        } else {
            Vec::new()
        };
        self.file_drag = Some(FileDrag { from: (x, y), at: (x, y), moving: false, paths, defer: keep.then_some((place, hit, ctrl)), out: None, cancelled: false });
        keep
    }

    /// The paths a press is dragging (taken once the selection is made).
    pub(super) fn set_drag_paths(&mut self, place: Place) {
        let paths = self.selected_paths(place);
        if let Some(drag) = self.file_drag.as_mut().filter(|d| d.paths.is_empty()) {
            drag.paths = paths;
        }
        if self.file_drag.as_ref().is_some_and(|d| d.paths.is_empty()) {
            // Nothing that can be dragged (My Computer): the click is
            // decided at once.
            if let Some(drag) = self.file_drag.take() {
                self.apply_defer(drag.defer);
            }
        }
    }

    /// A press whose selection waited for the release ended without a
    /// drag: select the item alone or, if Ctrl was held at the press,
    /// take it out of the selection.
    fn apply_defer(&mut self, defer: Option<(Place, usize, bool)>) {
        let Some((place, hit, ctrl)) = defer else { return };
        // The keys of the press decide, not those of the release.
        let (held, shift) = (self.mods.ctrl, self.mods.shift);
        self.mods.ctrl = ctrl;
        self.mods.shift = false;
        self.click_select(place, Some(hit), Button::Left);
        self.mods.ctrl = held;
        self.mods.shift = shift;
    }

    /// The pointer moved with items pressed: Some(whether the screen
    /// changed) while they are being dragged.
    pub(super) fn file_drag_move(&mut self, x: i32, y: i32) -> Option<bool> {
        let drag = self.file_drag.as_mut()?;
        if drag.cancelled {
            return Some(false);
        }
        drag.at = (x, y);
        if !drag.moving && ((x - drag.from.0).abs() > DRAG_DISTANCE || (y - drag.from.1).abs() > DRAG_DISTANCE) {
            drag.moving = true;
        }
        drag.moving.then_some(true)
    }

    /// The button came up with items pressed: whether that ended a drag
    /// (dropped where it is).
    pub(super) fn file_drag_up(&mut self, x: i32, y: i32, program_hit: bool) -> bool {
        let Some(mut drag) = self.file_drag.take() else { return false };
        if drag.cancelled {
            return true;
        }
        if !drag.moving {
            self.apply_defer(drag.defer);
            return false;
        }
        let keys = key_state(self.mods);
        // Over a program's window: its drop target (or WM_DROPFILES) gets
        // the files, in its process (the desktop sends them).
        if program_hit && y < self.screen.1 - taskbar_height() && self.shell_window_at(x, y, program_hit).is_none() {
            if let Some(volume) = &self.volume {
                let paths = drag.paths.iter().map(|p| volume.guest_path(p)).collect();
                self.file_drops.push(FileDrop { at: (x, y), keys, paths, out: drag.out.take() });
            }
            return true;
        }
        // Not on the program the drag was over: it hears DragLeave.
        if let Some(out) = drag.out.take().filter(|o| o.target().is_some()) {
            self.file_drops.push(FileDrop { at: (x, y), keys, paths: Vec::new(), out: Some(out) });
        }
        if y >= self.screen.1 - taskbar_height() {
            return true;
        }
        let Some(dir) = self.drop_dir_at(x, y, program_hit) else { return true };
        // Onto one of the items dragged: nothing.
        if drag.paths.iter().any(|p| same_path(p, &dir)) {
            return true;
        }
        let cut = match dragdrop::shell_effect(keys, DROP_ALLOWED) {
            DROPEFFECT_MOVE => true,
            DROPEFFECT_COPY => false,
            DROPEFFECT_LINK => {
                let sources = self.shortcuts(&dir, &drag.paths);
                self.transfer(Transfer { sources, cut: false, dir, done: Done::Nothing, drop: None });
                return true;
            }
            _ => return true,
        };
        let sources = drag.paths.into_iter().map(Incoming::Path).collect();
        self.transfer(Transfer { sources, cut, dir, done: Done::Nothing, drop: None });
        true
    }

    /// Whether files are being dragged.
    pub fn dragging_files(&self) -> bool {
        self.file_drag.as_ref().is_some_and(|d| d.moving)
    }

    /// Esc while the shell drags files (#704): the drag ends with nothing
    /// dropped, as in Explorer. The program window it was over hears
    /// DragLeave (the desktop hands it over, [`Shell::take_file_drops`]),
    /// the pointer is the usual one again, and the button's release, when
    /// it comes, does nothing. Whether there was a drag to end.
    pub fn cancel_file_drag(&mut self) -> bool {
        let keys = key_state(self.mods);
        let Some(drag) = self.file_drag.as_mut().filter(|d| d.moving && !d.cancelled) else { return false };
        drag.cancelled = true;
        drag.moving = false;
        drag.defer = None;
        let (at, out) = (drag.at, drag.out.take());
        if let Some(out) = out.filter(|o| o.target().is_some()) {
            self.file_drops.push(FileDrop { at, keys, paths: Vec::new(), out: Some(out) });
        }
        true
    }

    /// Ctrl, Shift or Alt pressed or let go while the shell drags files
    /// (#663): what a drop would do changes at once, pointer and all, as
    /// in Explorer's drag loop, and programs do not hear the keys (Alt
    /// would open the menu bar of the one with the keyboard). Whether the
    /// drag took them.
    pub fn drag_modifiers(&mut self, mods: Mods) -> bool {
        if !self.dragging_files() {
            return false;
        }
        self.mods = mods;
        true
    }

    /// The shell's drag of files, each step of the desktop (#665): the
    /// program window `under` the pointer (top-level: pid, hwnd), when
    /// one is, hears of the drag through `wire`, its answer read. Whether
    /// the pointer's shape may have changed.
    pub fn program_drag_step(&mut self, wire: &mut dyn Wire, under: Option<(u32, u32)>, now_us: u64) -> bool {
        let keys = key_state(self.mods);
        let Some(drag) = self.file_drag.as_ref().filter(|d| d.moving) else { return false };
        let at = drag.at;
        // A shell window or the taskbar over the program: not the program.
        let target = under.filter(|_| at.1 < self.screen.1 - taskbar_height() && self.shell_window_at(at.0, at.1, true).is_none());
        let names: Option<Vec<String>> = match (&self.volume, &drag.out, target) {
            (Some(volume), None, Some(_)) => Some(drag.paths.iter().map(|p| volume.guest_path(p)).collect()),
            _ => None,
        };
        let Some(drag) = self.file_drag.as_mut() else { return false };
        if let Some(names) = names {
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            drag.out = Some(Outgoing::new(dragdrop::file_entries(&refs), DROP_ALLOWED));
        }
        match drag.out.as_mut() {
            Some(out) => out.step(wire, at, keys | dragdrop::MK_LBUTTON, target, now_us),
            None => false,
        }
    }

    /// The pointer while the shell drags files: OLE's drag cursors for
    /// what a drop there would do. None when not dragging.
    pub fn drag_cursor(&self, x: i32, y: i32, program_hit: bool) -> Option<Shape> {
        let drag = self.file_drag.as_ref().filter(|d| d.moving)?;
        if y >= self.screen.1 - taskbar_height() {
            return Some(Shape::No);
        }
        // Over a program: what its drop target said it would do (the
        // no-drop pointer while it has not said, or takes nothing).
        if program_hit && self.shell_window_at(x, y, program_hit).is_none() {
            let effect = drag.out.as_ref().and_then(Outgoing::effect).unwrap_or(dragdrop::DROPEFFECT_NONE);
            return Some(dragdrop::cursor_for(effect));
        }
        let Some(dir) = self.drop_dir_at(x, y, program_hit) else { return Some(Shape::No) };
        let effect = dragdrop::shell_effect(key_state(self.mods), DROP_ALLOWED);
        let nothing = drag.paths.iter().any(|p| same_path(p, &dir) || (effect == DROPEFFECT_MOVE && p.len() == dir.len() + 1 && same_path(&p[..dir.len()], &dir)));
        Some(if nothing { Shape::No } else { dragdrop::cursor_for(effect) })
    }

    /// The files dropped on programs' windows since the desktop last
    /// looked (and drags that left one).
    pub fn take_file_drops(&mut self) -> Vec<FileDrop> {
        std::mem::take(&mut self.file_drops)
    }

    /// The folder a drop at (x, y) goes into: the folder under the pointer
    /// in the folder window (else the folder it shows), a folder's icon on
    /// the desktop (else the desktop's folder). None over a program, the
    /// taskbar, Settings, or inside a ZIP file.
    pub(super) fn drop_dir_at(&self, x: i32, y: i32, program_hit: bool) -> Option<VolPath> {
        if y >= self.screen.1 - taskbar_height() || !self.writable() {
            return None;
        }
        match self.shell_window_at(x, y, program_hit) {
            Some(ShellWindow::Explorer) => {
                if self.zip_view().is_some() {
                    return None;
                }
                let e = self.explorer.as_ref()?;
                let rows = self.rows_rect(e);
                let (x, y) = e.point(x, y);
                if rows.contains(x, y) {
                    let index = e.scroll + ((y - rows.top) / ROW_HEIGHT) as usize;
                    if let Some(entry) = e.entries.get(index).filter(|entry| entry.is_dir) {
                        return Some(join(&e.path, &entry.name));
                    }
                }
                Some(e.path.clone())
            }
            Some(ShellWindow::Settings | ShellWindow::GetStarted) => None,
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
        let mut over = vec![(Rect::new(0, height - taskbar_height(), width, height), false)];
        if let Some(dialog) = &self.dialog {
            over.push((dialog.rect, false));
        }
        if let Some(window) = &self.taskmgr {
            over.push((window.rect, false));
        }
        let mut under = Vec::new();
        for window in self.front_first() {
            let takes = window == ShellWindow::Explorer && self.zip_view().is_none() && self.writable();
            let places = if self.window_in_use() == Some(window) { &mut over } else { &mut under };
            places.extend(self.window_rect(window).map(|rect| (rect, takes)));
        }
        ShellPlaces { over, under, desktop: !self.secure_shown() && self.desktop_dir().is_some() }
    }

    /// A program's drag dropped on the folder window or the desktop, as
    /// Explorer takes it: its files moved or copied there, as the drop's
    /// effect says; files that are not on a disk written there; a picture
    /// saved as a PNG file, text as a text file (#662). Whether the
    /// screen changed.
    pub fn drop_from_program(&mut self, drop: &ShellDrop) -> bool {
        let taken = self.take_drop(drop);
        // Done with it, unless "Replace or Skip Files" asks first.
        if !self.conflict_shown().is_some_and(|ask| ask.op.drop == Some(drop.id)) {
            dragdrop::shell_drop_done(drop.id);
        }
        taken
    }

    fn take_drop(&mut self, drop: &ShellDrop) -> bool {
        if std::env::var_os("OTW_TRACE_DRAG").is_some() {
            let takes = dragdrop::shell_takes(&drop.entries);
            let exists: Vec<bool> = match &takes {
                ShellTakes::Files(names) => names.iter().map(|n| !self.existing_paths(std::slice::from_ref(n)).is_empty()).collect(),
                _ => Vec::new(),
            };
            eprintln!("[shell] drop {} at {:?}, effect {:#x}: {takes:?} (there: {exists:?})", drop.id, drop.at, drop.effect);
        }
        let Some(dir) = self.drop_dir_at(drop.at.0, drop.at.1, false) else { return false };
        let sources = match dragdrop::shell_takes(&drop.entries) {
            ShellTakes::Files(names) => {
                let paths = self.existing_paths(&names);
                if paths.is_empty() {
                    return false;
                }
                let cut = match drop.effect {
                    DROPEFFECT_MOVE => true,
                    DROPEFFECT_COPY => false,
                    DROPEFFECT_LINK => {
                        let sources = self.shortcuts(&dir, &paths);
                        self.transfer(Transfer { sources, cut: false, dir, done: Done::Nothing, drop: Some(drop.id) });
                        return true;
                    }
                    _ => return false,
                };
                self.transfer(Transfer { sources: paths.into_iter().map(Incoming::Path).collect(), cut, dir, done: Done::Nothing, drop: Some(drop.id) });
                return true;
            }
            _ if drop.effect & DROPEFFECT_COPY == 0 => return false,
            ShellTakes::Virtual(files) => {
                let contents = dragdrop::contents_of(&drop.entries);
                files
                    .iter()
                    .enumerate()
                    .map(|(index, file)| {
                        let name = file.name.replace('/', "\\");
                        if file.dir {
                            Incoming::Folder(name)
                        } else {
                            let written = file.written.map(crate::win32::clock::us_of_filetime);
                            Incoming::File { name, bytes: contents.get(index).map(|b| b.to_vec()).unwrap_or_default(), written }
                        }
                    })
                    .collect()
            }
            ShellTakes::Picture => match picture_png(&drop.entries) {
                Some(bytes) => vec![self.new_file(&dir, "Picture", "png", bytes)],
                None => return false,
            },
            ShellTakes::Text(text) => {
                let stem = scrap_name(&text);
                vec![self.new_file(&dir, &stem, "txt", text_file(&text))]
            }
            ShellTakes::Nothing => return false,
        };
        self.transfer(Transfer { sources, cut: false, dir, done: Done::Nothing, drop: Some(drop.id) });
        true
    }

    /// Shortcuts to `paths` for `dir`, as Explorer makes them on a link
    /// drop: `X - Shortcut.lnk` (`X - Shortcut (2).lnk`, ... when that is
    /// taken), pointing at the item and (a file) starting in its folder; a
    /// shortcut's is a copy of it.
    pub(super) fn shortcuts(&self, dir: &[String], paths: &[VolPath]) -> Vec<Incoming> {
        let Some(volume) = &self.volume else { return Vec::new() };
        let mut taken: Vec<String> = volume.list(dir).unwrap_or_default().into_iter().map(|e| e.name.to_ascii_lowercase()).collect();
        paths
            .iter()
            .filter_map(|path| {
                let name = path.last()?;
                let bytes = if extension(name) == "LNK" {
                    volume.read(path).ok()?
                } else {
                    let is_dir = volume.is_dir(path);
                    let working_dir = match volume.parent(path) {
                        Some(parent) if !is_dir => volume.guest_path(&parent),
                        _ => String::new(),
                    };
                    lnk::write(&lnk::ShellLink { target: volume.guest_path(path), working_dir, ..Default::default() })
                };
                let stem = shortcut_stem(name);
                let file = (1..)
                    .map(|n: usize| if n == 1 { format!("{stem}.lnk") } else { format!("{stem} ({n}).lnk") })
                    .find(|candidate| !taken.contains(&candidate.to_ascii_lowercase()))?;
                taken.push(file.to_ascii_lowercase());
                Some(Incoming::File { name: file, bytes, written: None })
            })
            .collect()
    }

    /// A file of a name of its own in `dir` (`stem.ext`, `stem (2).ext`,
    /// ...), as a new scrap or picture gets.
    fn new_file(&self, dir: &[String], stem: &str, ext: &str, bytes: Vec<u8>) -> Incoming {
        let name = self.volume.as_ref().map(|v| v.unique_name(dir, stem, ext)).unwrap_or_else(|| format!("{stem}.{ext}"));
        Incoming::File { name, bytes, written: None }
    }

    /// The volume's paths of files named by their Windows paths, those
    /// that are there.
    fn existing_paths(&self, names: &[String]) -> Vec<VolPath> {
        let Some(volume) = &self.volume else { return Vec::new() };
        names.iter().map(|name| volume.canonical(&volume::from_guest(name))).filter(|path| !path.is_empty() && volume.exists(path)).collect()
    }

    /// Move (`cut`) or copy what `request` names into its folder, as
    /// Explorer does: the user's rights first (where an administrator's
    /// would do, Continue offers them, and the operation goes on with
    /// them); then, when files are in the way, "Replace or Skip Files".
    pub(super) fn transfer(&mut self, request: Transfer) {
        let Some(volume) = self.volume.clone() else { return };
        let retry = Elevated::Transfer(Box::new(request.clone()));
        let dir = request.dir.clone();
        // May the user write there, and (a move) take them from where
        // they are?
        for source in &request.sources {
            let target = join(&dir, &top_name(source));
            if self.denied_elevating(&target, FileOp::Write, retry.clone()) {
                return;
            }
            if let (true, Incoming::Path(path)) = (request.cut, source) {
                if self.denied_elevating(path, FileOp::Delete, retry.clone()) {
                    return;
                }
            }
        }
        let op = match self.plan(&volume, &request) {
            Ok(op) => op,
            Err((title, text)) => {
                self.message(&title, &text);
                self.refresh();
                return;
            }
        };
        if op.conflicts().is_empty() {
            return self.run_operation(op, &[]);
        }
        self.ask_conflicts(op);
    }

    /// "Replace or Skip Files" for the files in the way of `op`.
    fn ask_conflicts(&mut self, op: Operation) {
        let hkcu = self.user_hkcu();
        let clock = crate::win32::clock::format::ClockFormat::of_user(&hkcu);
        let zone = crate::win32::clock::zone::current();
        let local = move |us: i64| crate::win32::clock::zone::to_local_us(&zone, us);
        let ask = Ask::new(op, &clock, &local);
        self.commit_rename();
        self.menu = None;
        self.show_conflict(ask);
    }

    /// The question shown (again, as it changed view).
    pub(super) fn show_conflict(&mut self, ask: Ask) {
        let (title, text) = (ask.title(), ask.text());
        self.dialog = Some(self.make_dialog(&title, &text, DialogKind::Conflict(Box::new(ask))));
    }

    /// The user's answer: every file in the way replaced or skipped, or
    /// each as they chose.
    pub(super) fn conflict_answered(&mut self, ask: Ask, all: Option<Resolution>) {
        let count = ask.op.conflicts().len();
        let resolutions = match all {
            Some(resolution) => vec![resolution; count],
            None => ask.resolutions(),
        };
        self.run_operation(ask.op, &resolutions);
    }

    /// A press in "Replace or Skip Files": a command link, or a box of
    /// the compare view. Whether it was one.
    pub(super) fn conflict_press(&mut self, x: i32, y: i32) -> bool {
        let Some(dialog) = &mut self.dialog else { return false };
        // Laid out at 100 % (#1802).
        let (x, y) = dialog.point(x, y);
        let (left, top, right) = Self::chooser_area(dialog);
        let DialogKind::Conflict(ask) = &mut dialog.kind else { return false };
        if ask.compare.is_some() {
            let (all_new, all_old) = ask.heading_rects(left, top, right);
            if all_new.contains(x, y) || all_old.contains(x, y) {
                let new = all_new.contains(x, y);
                ask.compare_focus = conflict::CompareFocus::Heading(new);
                ask.toggle_all(new);
                return true;
            }
            let rows = ask.row_rects(left, top, right);
            if let Some(&(index, new, _)) = rows.iter().find(|(_, new, old)| new.contains(x, y) || old.contains(x, y)) {
                let is_new = new.contains(x, y);
                ask.compare_focus = conflict::CompareFocus::Cell(index, is_new);
                ask.toggle(index, is_new);
                return true;
            }
            return false;
        }
        let Some(index) = ask.link_rects(left, top, right).iter().position(|r| r.contains(x, y)) else { return false };
        self.conflict_link(index);
        true
    }

    /// Command link `index` chosen: all replaced, all skipped, or the
    /// compare view.
    fn conflict_link(&mut self, index: usize) {
        let Some(Dialog { kind: DialogKind::Conflict(mut ask), .. }) = self.dialog.take() else { return };
        match ask.link(index) {
            Some(resolution) => self.conflict_answered(*ask, Some(resolution)),
            None => self.show_conflict(*ask),
        }
        self.dialog_closed();
    }

    /// A key in "Replace or Skip Files": Tab, Shift+Tab and the arrows
    /// move round its controls, Space ticks a box or presses a button,
    /// Enter presses what is chosen, the links' letters take theirs, and
    /// Esc cancels. Whether it was the dialog's.
    pub(super) fn conflict_key(&mut self, key: Key, mods: Mods) -> bool {
        use conflict::CompareFocus;
        let Some(Dialog { kind: DialogKind::Conflict(ask), .. }) = &mut self.dialog else { return false };
        if key == Key::Escape {
            self.dialog_choice(DialogButton::Cancel);
            return true;
        }
        let moves = matches!(key, Key::Tab | Key::Left | Key::Right | Key::Up | Key::Down);
        if moves && (mods.ctrl || mods.alt) {
            return true;
        }
        if ask.compare.is_some() {
            match key {
                Key::Tab => {
                    ask.tab_compare(mods.shift);
                    return true;
                }
                Key::Left | Key::Right | Key::Up | Key::Down => {
                    let count = ask.facts.len();
                    ask.compare_focus = match (ask.compare_focus, key) {
                        (CompareFocus::Heading(new), Key::Left | Key::Right) => CompareFocus::Heading(!new),
                        (CompareFocus::Heading(new), Key::Down) if count > 0 => CompareFocus::Cell(0, new),
                        (CompareFocus::Cell(row, new), Key::Left | Key::Right) => CompareFocus::Cell(row, !new),
                        (CompareFocus::Cell(0, new), Key::Up) => CompareFocus::Heading(new),
                        (CompareFocus::Cell(row, new), Key::Up) => CompareFocus::Cell(row - 1, new),
                        (CompareFocus::Cell(row, new), Key::Down) if row + 1 < count => CompareFocus::Cell(row + 1, new),
                        (CompareFocus::Continue, _) => CompareFocus::Cancel,
                        (CompareFocus::Cancel, _) if ask.can_continue() => CompareFocus::Continue,
                        (same, _) => same,
                    };
                    ask.follow();
                    return true;
                }
                Key::Char(' ') if !mods.ctrl && !mods.alt => match ask.compare_focus {
                    CompareFocus::Heading(new) => ask.toggle_all(new),
                    CompareFocus::Cell(row, new) => ask.toggle(row, new),
                    CompareFocus::Continue => self.dialog_choice(DialogButton::Ok),
                    CompareFocus::Cancel => self.dialog_choice(DialogButton::Cancel),
                },
                Key::Enter => {
                    let choice = if ask.compare_focus == CompareFocus::Cancel { DialogButton::Cancel } else { DialogButton::Ok };
                    self.dialog_choice(choice);
                }
                Key::Char('c' | 'C') if mods.alt && !mods.ctrl => self.dialog_choice(DialogButton::Ok),
                _ => {}
            }
            return true;
        }
        let many = ask.facts.len() > 1;
        let link = match key {
            Key::Tab if mods.shift => {
                ask.focus = (ask.focus + 3) % 4;
                return true;
            }
            Key::Up | Key::Left => {
                ask.focus = (ask.focus + 3) % 4;
                return true;
            }
            Key::Down | Key::Right | Key::Tab => {
                ask.focus = (ask.focus + 1) % 4;
                return true;
            }
            Key::Enter | Key::Char(' ') if !mods.ctrl && !mods.alt => {
                if ask.focus == 3 {
                    self.dialog_choice(DialogButton::Cancel);
                    return true;
                }
                ask.focus
            }
            Key::Char('r' | 'R') if !mods.ctrl => 0,
            Key::Char('s' | 'S') if !mods.ctrl => 1,
            Key::Char('c' | 'C') if !many && !mods.ctrl => 2,
            Key::Char('l' | 'L') if many && !mods.ctrl => 2,
            _ => return false,
        };
        self.conflict_link(link);
        true
    }

    /// The question shown, if it is (scripted input and tests).
    pub(super) fn conflict_shown(&self) -> Option<&Ask> {
        match &self.dialog.as_ref()?.kind {
            DialogKind::Conflict(ask) => Some(ask),
            _ => None,
        }
    }

    /// Its command links, or its compare view's rows (tests).
    #[cfg(test)]
    pub(super) fn conflict_rects(&self) -> Option<(Vec<Rect>, Vec<(usize, Rect, Rect)>)> {
        let dialog = self.dialog.as_ref()?;
        let DialogKind::Conflict(ask) = &dialog.kind else { return None };
        let (left, top, right) = Self::chooser_area(dialog);
        Some((ask.link_rects(left, top, right), ask.row_rects(left, top, right)))
    }

    /// What `request` writes, item by item: each top-level item into the
    /// folder; a folder onto one of the same name merged into it (its
    /// files, those in the way, asked about); a copy into its own folder
    /// as "Copy of" it. The error's title and text when it cannot be.
    fn plan(&self, volume: &Volume, request: &Transfer) -> Result<Operation, (String, String)> {
        let dir = &request.dir;
        let mut op = Operation {
            cut: request.cut,
            items: Vec::new(),
            merged: Vec::new(),
            count: request.sources.len(),
            from: String::new(),
            to: volume.title(dir),
            acting: self.acting.clone(),
            done: request.done,
            drop: request.drop,
        };
        let title = if request.cut { "Error Moving File or Folder" } else { "Error Copying File or Folder" };
        for source in &request.sources {
            match source {
                Incoming::Path(path) => {
                    let name = path.last().cloned().unwrap_or_default();
                    if op.from.is_empty() {
                        op.from = volume.parent(path).map(|parent| volume.title(&parent)).unwrap_or_default();
                    }
                    let same_dir = path.len() == dir.len() + 1 && same_path(&path[..dir.len()], dir);
                    if request.cut && same_dir {
                        continue;
                    }
                    // A folder into itself.
                    if dir.len() >= path.len() && same_path(&dir[..path.len()], path) {
                        let verb = if request.cut { "move" } else { "copy" };
                        return Err((title.into(), format!("Cannot {verb} {name}: the destination folder is a subfolder of the source folder.")));
                    }
                    if same_dir {
                        let copy = volume.copy_name(dir, &name);
                        op.items.push(Item { source: Source::Path(path.clone()), target: join(dir, &copy), conflict: None });
                        continue;
                    }
                    plan_path(volume, path, join(dir, &name), request.cut, &mut op);
                }
                Incoming::File { name, bytes, written } => {
                    let Some(target) = place_named(volume, dir, name, &mut op) else { continue };
                    let new = Facts { size: bytes.len() as u64, written: *written };
                    let conflict = match volume.entry(&target) {
                        Some(entry) => Some((new, facts_of(volume, &target, entry.size))),
                        None => None,
                    };
                    op.items.push(Item { source: Source::Bytes(bytes.clone()), target, conflict });
                }
                Incoming::Folder(name) => {
                    if let Some(target) = place_named(volume, dir, name, &mut op) {
                        op.items.push(Item { source: Source::Folder, target, conflict: None });
                    }
                }
            }
        }
        Ok(op)
    }

    /// Do what `op` planned, `resolutions` for its files in the way in
    /// order; then what it was for.
    pub(super) fn run_operation(&mut self, op: Operation, resolutions: &[Resolution]) {
        let Some(volume) = self.volume.clone() else { return };
        let saved = std::mem::replace(&mut self.acting, op.acting.clone());
        let mut answers = resolutions.iter().copied();
        let mut failed = None;
        for item in &op.items {
            let resolution = match item.conflict {
                Some(_) => answers.next().unwrap_or(Resolution::Skip),
                None => Resolution::Replace,
            };
            let mut target = item.target.clone();
            match (item.conflict.is_some(), resolution) {
                (_, Resolution::Skip) => continue,
                (true, Resolution::KeepBoth) => {
                    let (parent, name) = target.split_at(target.len() - 1);
                    let name = &name[0];
                    let (stem, ext) = match name.rsplit_once('.') {
                        Some((stem, ext)) if !stem.is_empty() => (stem, ext),
                        _ => (name.as_str(), ""),
                    };
                    target = join(parent, &volume.unique_name(parent, stem, ext));
                }
                (true, Resolution::Replace) => {
                    if self.denied(&target, FileOp::Delete) {
                        failed = Some(String::new());
                        break;
                    }
                    if let Err(error) = volume.delete(&target) {
                        failed = Some(error);
                        break;
                    }
                }
                (false, _) => {}
            }
            let result = match &item.source {
                Source::Path(path) if op.cut => volume.move_to(path, &target),
                Source::Path(path) => volume.copy(path, &target),
                Source::Bytes(bytes) => volume.write(&target, bytes),
                Source::Folder => volume.create_dir(&target),
            };
            if let Err(error) = result {
                failed = Some(error);
                break;
            }
        }
        // A move's folders merged into others: gone, once emptied (a
        // file skipped keeps its folder).
        for folder in &op.merged {
            if volume.list(folder).is_ok_and(|entries| entries.is_empty()) {
                let _ = volume.delete(folder);
            }
        }
        self.acting = saved;
        if let Some(id) = op.drop {
            dragdrop::shell_drop_done(id);
        }
        match failed {
            Some(error) => {
                if !error.is_empty() {
                    self.message(if op.cut { "Error Moving File" } else { "Error Copying File" }, &error);
                }
            }
            None if op.done == Done::EmptyClipboard => {
                // Moved: the clipboard no longer offers them (as Explorer).
                self.clip = None;
                self.clip_sequence = super::clipboard().replace_from_shell(Vec::new());
            }
            None => {}
        }
        self.refresh();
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

    /// The files Paste shortcut makes shortcuts to (#705): those on the
    /// clipboard when its `Preferred DropEffect` allows a link (Copy's
    /// does, Cut's does not: Explorer greys the item then) and they are
    /// on a disk (not items of a ZIP file the shell copied).
    pub(super) fn shortcut_sources(&self) -> Option<Vec<VolPath>> {
        if self.clip_is_ours() && self.clip.as_ref().is_some_and(|c| c.zip.is_some()) {
            return None;
        }
        let names = super::clipboard().with(|c| link_files_of(&c.entries))?;
        let paths = self.existing_paths(&names);
        (!paths.is_empty()).then_some(paths)
    }

    /// Whether Paste shortcut has anything to make shortcuts to.
    pub(super) fn can_paste_shortcut(&self) -> bool {
        self.shortcut_sources().is_some()
    }

    /// Paste shortcut in the folder window or on the desktop (#705):
    /// shortcuts to the clipboard's files, named as a link drop names
    /// them (`X - Shortcut.lnk`, [`Shell::shortcuts`]); the clipboard
    /// keeps them.
    pub(super) fn paste_shortcuts(&mut self, place: Place) {
        if !self.place_writable(place) {
            return;
        }
        let (Some(dir), Some(paths)) = (self.place_dir(place), self.shortcut_sources()) else { return };
        let sources = self.shortcuts(&dir, &paths);
        self.transfer(Transfer { sources, cut: false, dir, done: Done::Nothing, drop: None });
    }

    /// The clipboard's files pasted into `dir`: moved after Cut (and then
    /// the clipboard emptied, as Explorer does), copied otherwise.
    pub(super) fn paste_files(&mut self, dir: VolPath) {
        let Some((paths, cut)) = self.clipboard_files() else { return };
        let done = if cut { Done::EmptyClipboard } else { Done::Nothing };
        self.transfer(Transfer { sources: paths.into_iter().map(Incoming::Path).collect(), cut, dir, done, drop: None });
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

/// The files of clipboard contents a shortcut may be made to: all of
/// them unless a `Preferred DropEffect` says no link (Cut's move).
pub(super) fn link_files_of(entries: &[(ClipFormat, Vec<u8>)]) -> Option<Vec<String>> {
    let names = dragdrop::files_of(entries);
    let effect = entries
        .iter()
        .find(|(f, _)| *f == ClipFormat::Named(PREFERRED_DROP_EFFECT.into()))
        .and_then(|(_, bytes)| bytes.get(..4))
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .unwrap_or(DROPEFFECT_LINK);
    (!names.is_empty() && effect & DROPEFFECT_LINK != 0).then_some(names)
}

/// What Windows 10's Explorer calls a shortcut to an item named `name`:
/// the name it shows (a shortcut's without its `.lnk`) and " - Shortcut".
pub(super) fn shortcut_stem(name: &str) -> String {
    let shown = if extension(name) == "LNK" { stem(name) } else { name };
    format!("{shown} - Shortcut")
}

/// Whether two paths name the same item (names compare without case).
fn same_path(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.eq_ignore_ascii_case(y))
}

/// The name an item goes by at the top of the folder it goes into.
fn top_name(source: &Incoming) -> String {
    match source {
        Incoming::Path(path) => path.last().cloned().unwrap_or_default(),
        Incoming::File { name, .. } | Incoming::Folder(name) => name.split('\\').find(|c| !c.is_empty()).map(clean_name).unwrap_or_default(),
    }
}

/// Plan `source` going to `target`: there is nothing there, it goes as a
/// whole; a folder onto a folder, merged (its items each planned); else
/// the one there is in the way.
fn plan_path(volume: &Volume, source: &[String], target: VolPath, cut: bool, op: &mut Operation) {
    let Some(there) = volume.entry(&target) else {
        op.items.push(Item { source: Source::Path(source.to_vec()), target, conflict: None });
        return;
    };
    let source_dir = volume.is_dir(source);
    if source_dir && there.is_dir {
        for entry in volume.list(source).unwrap_or_default() {
            plan_path(volume, &join(source, &entry.name), join(&target, &entry.name), cut, op);
        }
        if cut {
            op.merged.push(source.to_vec());
        }
        return;
    }
    let size = volume.entry(source).map_or(0, |e| e.size);
    let conflict = (facts_of(volume, source, size), facts_of(volume, &target, there.size));
    op.items.push(Item { source: Source::Path(source.to_vec()), target, conflict: Some(conflict) });
}

/// Where a program's file named `name` (perhaps `folder\\name`) goes in
/// `dir`: the folders on the way planned (made, or merged into those
/// there). None for a name with nothing in it.
fn place_named(volume: &Volume, dir: &[String], name: &str, op: &mut Operation) -> Option<VolPath> {
    let parts: Vec<String> = name.split('\\').filter(|c| !c.is_empty() && *c != "." && *c != "..").map(clean_name).collect();
    let (last, folders) = parts.split_last()?;
    let mut at = dir.to_vec();
    for folder in folders {
        at = join(&at, folder);
        let planned = op.items.iter().any(|i| same_path(&i.target, &at));
        if !planned && !volume.is_dir(&at) {
            op.items.push(Item { source: Source::Folder, target: at.clone(), conflict: None });
        }
    }
    Some(join(&at, last))
}

/// A name a program gave, with what a file name cannot have replaced.
fn clean_name(name: &str) -> String {
    name.chars().map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '|' | '?' | '*') || (c as u32) < 32 { '_' } else { c }).collect::<String>().trim_end_matches(['.', ' ']).to_string()
}

/// A file's size and last write on the volume.
fn facts_of(volume: &Volume, path: &[String], size: u64) -> Facts {
    let written = volume
        .host_path(path)
        .and_then(|host| std::fs::metadata(host).ok())
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|since| since.as_micros() as i64);
    Facts { size, written }
}

/// A dropped picture as a PNG file: the source's own PNG, else its
/// DIB (version 5 first).
fn picture_png(entries: &[(ClipFormat, Vec<u8>)]) -> Option<Vec<u8>> {
    use crate::win32::clipboard::{dib_to_surface, dibv5_to_dib, CF_DIB, CF_DIBV5};
    let find = |format: ClipFormat| entries.iter().find(|(f, b)| *f == format && !b.is_empty()).map(|(_, b)| b.clone());
    if let Some(png) = find(ClipFormat::Named("PNG".into())) {
        return Some(png);
    }
    let dib = find(ClipFormat::Standard(CF_DIBV5)).and_then(|v5| dibv5_to_dib(&v5)).or_else(|| find(ClipFormat::Standard(CF_DIB)))?;
    let surface = dib_to_surface(&dib)?;
    Some(super::capture::png_file(&surface))
}

/// The name of a text file made of dropped text, as the shell's scraps
/// were named: `Text Scrap 'its first words'`.
pub(super) fn scrap_name(text: &str) -> String {
    let first = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let mut words = String::new();
    for c in first.chars() {
        if words.chars().count() >= 32 {
            words = words.trim_end().to_string();
            words.push_str("...");
            break;
        }
        words.push(if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { ' ' } else { c });
    }
    let words = words.trim();
    if words.is_empty() {
        "Text Scrap".into()
    } else {
        format!("Text Scrap '{words}'")
    }
}

/// Dropped text as a text file, its lines ending in CR LF: in the ANSI
/// code page when that holds it, else UTF-16 with its byte order mark
/// (as Notepad saves "Unicode").
pub(super) fn text_file(text: &str) -> Vec<u8> {
    use crate::win32::unicode::string_to_cp_exact;
    let mut crlf = String::with_capacity(text.len() + 16);
    let mut previous = '\0';
    for c in text.chars() {
        if c == '\n' && previous != '\r' {
            crlf.push('\r');
        }
        crlf.push(c);
        previous = c;
    }
    if let Some(ansi) = string_to_cp_exact(&crlf) {
        return ansi;
    }
    [0xFF, 0xFE].into_iter().chain(crlf.encode_utf16().flat_map(u16::to_le_bytes)).collect()
}
