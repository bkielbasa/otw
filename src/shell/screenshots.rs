//! Screenshots on the desktop (#504): the keys that take them, the
//! overlay (`capture::Session`) and what becomes of a picture.
//!
//! - **Print Screen** and **Win+Shift+S** open the overlay (Windows 11's
//!   default for Print Screen since 2023); **Alt+Print Screen** takes the
//!   window in use at once, **Win+Print Screen** every screen at once.
//!   The launcher has "Take a screenshot" (#586) too. Settings, Clipboard
//!   (#2442, `prefs`) can make Print Screen take the whole screen at
//!   once, as before Windows 11, and keep screenshots on the clipboard
//!   alone.
//! - **A program hears Print Screen first where Windows lets it:** the
//!   key goes past the programs' low-level keyboard hooks before the
//!   shell (the desktop's `keyboard_key`, #814), and one that refuses it
//!   keeps it; otherwise it is the shell's and the program in use gets no
//!   key message for it, as for the shell's other keys (Win+letter,
//!   Ctrl+Shift+Esc).
//! - The desktop hands the shell the screen as it is ([`Shell::wants_screen`],
//!   [`Shell::screen_taken`]): composed without the shell's own capture
//!   parts, without the pointer (drawn in again if asked).
//! - **Afterwards** the picture is on the clipboard (CF_DIB, which
//!   programs also get as CF_BITMAP and CF_DIBV5, and "PNG"), saved in
//!   Pictures\Screenshots as a PNG named by the time, and a notice
//!   (#499) shows it small: a click opens it, its buttons copy it again
//!   or save it elsewhere (a .bmp name saves a BMP).
//! - **A delay** waits with a countdown at the top of the screen that is
//!   never in the picture (the screen is taken once it is gone); a click
//!   on it or Print Screen again calls it off. The keyboard stays with
//!   the programs meanwhile, so a menu can be opened.
//! - **Markup** (#615): the notice's "Edit", or the overlay's "Then
//!   edit", opens the picture in the markup window (`markup`), which
//!   stays on top of the programs as Task Manager does. While the
//!   clipboard still holds the picture, it follows the edits (a blurred
//!   part is never pasted clear); Save writes over the file and the
//!   notice's thumbnail with it.
//! - **After a restart** (#617) a screenshot's notice gets its thumbnail
//!   again from its file, one a tick, newest first.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::time::{Duration, Instant};

use super::capture::{self, Frozen, Mode, Options, Outcome, Session, Shot};
use super::icons::Art;
use super::markup::{self, Editor};
use super::notice::{Action, App, Notice};
use super::volume::{join, VolPath};
use super::{Dialog, DialogKind, Edit, Key, Mods, PointerOutcome, Shell, ShellWindow};
use crate::win32::cursor::Shape;
use crate::win32::gfx::Rect;
use crate::win32::registry;

const REG_SZ: u32 = 1;
use crate::win32::user::Painter;

pub mod prefs;
pub use prefs::Prefs;

/// Where the user's choices are kept, under their HKCU.
pub const SAVED: &str = "Software\\OTW\\Screenshots";
/// A thumbnail's size at most (the notice scales it down).
const THUMBNAIL: (i32, i32) = (300, 120);

/// What happens once the screen is taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum After {
    /// The overlay, in this mode (else the one used last).
    Pick(Option<Mode>),
    /// This part of it (picked before a delay), as it is now; then the
    /// markup window if asked.
    Shot(Shot, bool),
    /// Every screen (Win+Print Screen).
    AllScreens,
    /// The window in use (Alt+Print Screen).
    ActiveWindow,
}

#[derive(Debug, Default)]
pub enum Stage {
    #[default]
    Off,
    /// Waiting out a delay: then the screen is taken for `then`.
    Countdown { until: Instant, shown: u32, then: After },
    /// The desktop is to hand over the screen (`wants_screen`).
    Freezing(After),
    /// The overlay is up.
    Picking(Box<Session>),
}

/// The screenshots' state in the shell.
#[derive(Debug, Default)]
pub struct State {
    pub stage: Stage,
    /// The region used last, offered again.
    last: Option<Rect>,
    /// The last picture saved, for tests and the launcher: its guest path.
    pub saved: Option<String>,
    /// The markup window (#615), and whether it has the keyboard.
    pub markup: Option<Box<Editor>>,
    pub markup_focus: bool,
    /// The picture last put on the clipboard: its file and the clipboard's
    /// sequence number then (the clipboard follows its edits while it
    /// still holds it).
    pub(super) copied: Option<(String, u32)>,
    /// The markup's picture as last copied (its version), and when it
    /// last changed since.
    pub(super) copied_version: u32,
    changed_at: Option<Instant>,
    /// Screenshots' files a thumbnail was made from again, or could not
    /// be (#617).
    thumbnails_tried: Vec<String>,
}

/// How long the markup's picture stays still before the clipboard takes
/// it (a shape moved with the keys is copied once, not at every key).
const FOLLOW: Duration = Duration::from_millis(400);

impl Shell {
    fn capture_key(&self) -> String {
        format!("{}\\{SAVED}", self.user_hkcu())
    }

    /// The user's choices (the mode, the delay, the pointer).
    pub fn capture_options(&self) -> Options {
        registry::query(&self.capture_key(), "Options").map_or_else(Options::default, |(_, data)| Options::parse(String::from_utf8_lossy(&data).trim_end_matches('\0')))
    }

    fn save_capture_options(&self, options: Options) {
        if self.capture_options() != options {
            registry::set(&self.capture_key(), "Options", REG_SZ, options.to_text().as_bytes());
            registry::flush();
        }
    }

    /// The user's choices in Settings (#2442): whether a screenshot is
    /// saved too, and what Print Screen alone does.
    pub fn screenshot_prefs(&self) -> Prefs {
        registry::query(&self.capture_key(), "Settings").map_or_else(Prefs::default, |(_, data)| Prefs::parse(String::from_utf8_lossy(&data).trim_end_matches('\0')))
    }

    pub fn set_screenshot_prefs(&self, prefs: Prefs) {
        if self.screenshot_prefs() != prefs {
            registry::set(&self.capture_key(), "Settings", REG_SZ, prefs.to_text().as_bytes());
            registry::flush();
        }
    }

    /// Begin a screenshot: the screen is taken now, or after `delay`
    /// seconds.
    pub fn start_capture(&mut self, then: After, delay: u32) {
        if self.secure_shown() {
            return;
        }
        self.screenshots.stage = if delay > 0 {
            Stage::Countdown { until: crate::shell::now() + Duration::from_secs(delay as u64), shown: delay, then }
        } else {
            Stage::Freezing(then)
        };
    }

    /// The screenshot keys (`prefs::key_takes`): Print Screen (the
    /// overlay, or the whole screen at once if the user chose so; again
    /// during a countdown, calls it off), Alt+Print Screen (the window in
    /// use), Win+Print Screen (every screen), Win+Shift+S (the overlay).
    pub(super) fn screenshot_key(&mut self, key: Key, mods: Mods) -> bool {
        // (The registry is read for a screenshot key alone.)
        if prefs::key_takes(key, mods, Prefs::default()).is_none() || self.secure_shown() {
            return false;
        }
        match self.screenshots.stage {
            Stage::Countdown { .. } | Stage::Freezing(_) => self.screenshots.stage = Stage::Off,
            Stage::Picking(_) => {}
            Stage::Off => {
                if let Some(then) = prefs::key_takes(key, mods, self.screenshot_prefs()) {
                    self.start_capture(then, 0);
                }
            }
        }
        true
    }

    /// Whether the desktop is to hand over the screen ([`Shell::screen_taken`]).
    pub fn wants_screen(&self) -> bool {
        matches!(self.screenshots.stage, Stage::Freezing(_))
    }

    /// The overlay is up: it has the whole screen, the pointer and the
    /// keyboard.
    pub fn capturing(&self) -> bool {
        matches!(self.screenshots.stage, Stage::Picking(_))
    }

    /// The keyboard is the capture's: the overlay is up, or comes up with
    /// the next frame (so a program that had the keyboard is told at once
    /// that the modifiers came up: the desktop asks right after the key).
    /// A capture at once (Alt or Win+Print Screen) leaves it where it was.
    pub fn capture_has_keyboard(&self) -> bool {
        matches!(self.screenshots.stage, Stage::Picking(_) | Stage::Freezing(After::Pick(_)))
    }

    /// The screen as the desktop composed it (the shell's capture parts
    /// left out, the pointer too), with the windows on it front first and
    /// the monitors. The shell's own windows go in front when it has the
    /// keyboard.
    pub fn screen_taken(&mut self, mut frozen: Frozen) {
        let Stage::Freezing(then) = core::mem::take(&mut self.screenshots.stage) else { return };
        let own = self.own_windows();
        if self.focus != super::Focus::Program && !own.is_empty() {
            // The shell has the keyboard: its windows are in front, the
            // first of them in use.
            let programs = core::mem::replace(&mut frozen.windows, own);
            frozen.windows.extend(programs);
            frozen.active = Some(0);
        } else {
            frozen.windows.extend(own);
        }
        let bounds = frozen.bounds();
        match then {
            After::Pick(mode) => {
                let mut options = self.capture_options();
                if let Some(mode) = mode {
                    options.mode = mode;
                }
                let session = Session::new(frozen, options, self.screenshots.last, self.panel_scale());
                self.screenshots.stage = Stage::Picking(Box::new(session));
            }
            After::Shot(shot, edit) => self.finish_capture(&frozen, &shot, edit),
            After::AllScreens => {
                let shot = Shot { rect: bounds, what: "Full screen".into(), pointer: self.capture_options().pointer };
                self.finish_capture(&frozen, &shot, false);
            }
            After::ActiveWindow => {
                let pointer = self.capture_options().pointer;
                let shot = match frozen.active.and_then(|i| frozen.windows.get(i)).or(frozen.windows.first()) {
                    Some(w) if !w.rect.intersect(&bounds).is_empty() => Shot { rect: w.rect.intersect(&bounds), what: if w.title.is_empty() { "Window".into() } else { w.title.clone() }, pointer },
                    _ => Shot { rect: bounds, what: "Full screen".into(), pointer },
                };
                self.finish_capture(&frozen, &shot, false);
            }
        }
    }

    /// The shell's own windows shown (Task Manager, Settings, the folder
    /// window), the one in front first.
    pub(super) fn own_windows(&self) -> Vec<capture::Target> {
        let mut out = Vec::new();
        // (On top of the others, the one in use first.)
        let markup = self.screenshots.markup.as_ref().map(|e| capture::Target { rect: e.rect, title: e.title() });
        let task_manager = self.taskmgr.as_ref().map(|w| capture::Target { rect: w.rect, title: "Task Manager".into() });
        let viewer = self.viewer.window.as_ref().map(|v| capture::Target { rect: v.rect, title: v.title() });
        let (front, back) = if self.viewer.over_markup { (viewer, markup) } else { (markup, viewer) };
        if self.screenshots.markup_focus || self.viewer.focus || !self.taskmgr_focus {
            out.extend(front);
            out.extend(back);
            out.extend(task_manager);
        } else {
            out.extend(task_manager);
            out.extend(front);
            out.extend(back);
        }
        let settings = self.settings.as_ref().map(|w| capture::Target { rect: w.rect, title: "Settings".into() });
        let explorer = self.explorer.as_ref().filter(|e| !e.minimized).map(|e| capture::Target { rect: e.rect, title: self.volume.as_ref().map_or_else(|| "Explorer".into(), |v| v.title(&e.path)) });
        let get_started = self.get_started().map(|w| capture::Target { rect: w.rect, title: super::get_started::window::TITLE.into() });
        let (mut settings, mut explorer, mut get_started) = (settings, explorer, get_started);
        out.extend(self.front_first().into_iter().filter_map(|window| match window {
            ShellWindow::Settings => settings.take(),
            ShellWindow::Explorer => explorer.take(),
            ShellWindow::GetStarted => get_started.take(),
        }));
        out
    }

    /// What the overlay's step came to.
    fn capture_outcome(&mut self, outcome: Outcome) -> bool {
        let Stage::Picking(session) = &self.screenshots.stage else { return false };
        let options = session.options;
        self.save_capture_options(options);
        match outcome {
            Outcome::Nothing => false,
            Outcome::Redraw => true,
            Outcome::Cancel => {
                self.screenshots.stage = Stage::Off;
                true
            }
            Outcome::Capture(shot) => {
                let Stage::Picking(session) = core::mem::take(&mut self.screenshots.stage) else { return true };
                if options.mode == Mode::Region {
                    self.screenshots.last = Some(shot.rect);
                }
                if options.delay > 0 {
                    // Taken again when the time is up (a menu opened
                    // meanwhile shows in it).
                    self.start_capture(After::Shot(shot, options.edit), options.delay);
                } else {
                    self.finish_capture(&session.frozen, &shot, options.edit);
                }
                true
            }
        }
    }

    /// A key while the overlay is up (it takes them all).
    pub(super) fn capture_key_in(&mut self, key: Key, mods: Mods) -> Option<bool> {
        let Stage::Picking(session) = &mut self.screenshots.stage else { return None };
        let outcome = session.key(key, mods);
        Some(self.capture_outcome(outcome))
    }

    /// A press: the overlay takes every one; the countdown's pill calls
    /// the delay off.
    pub(super) fn capture_down(&mut self, x: i32, y: i32, left: bool) -> Option<PointerOutcome> {
        match &mut self.screenshots.stage {
            Stage::Picking(session) => {
                let outcome = session.pointer_down(x, y, left);
                self.capture_outcome(outcome);
                Some(PointerOutcome::Handled)
            }
            Stage::Countdown { shown, .. } => {
                let shown = *shown;
                let (pill, _) = capture::countdown(self.primary(), shown, self.panel_scale());
                if pill.contains(x, y) {
                    self.screenshots.stage = Stage::Off;
                    return Some(PointerOutcome::Handled);
                }
                None
            }
            _ => None,
        }
    }

    pub(super) fn capture_up(&mut self, x: i32, y: i32) -> Option<PointerOutcome> {
        let Stage::Picking(session) = &mut self.screenshots.stage else { return None };
        let outcome = session.pointer_up(x, y);
        self.capture_outcome(outcome);
        Some(PointerOutcome::Handled)
    }

    pub(super) fn capture_move(&mut self, x: i32, y: i32) -> Option<bool> {
        let Stage::Picking(session) = &mut self.screenshots.stage else { return None };
        let outcome = session.pointer_move(x, y);
        Some(self.capture_outcome(outcome))
    }

    pub(super) fn capture_cursor(&self, x: i32, y: i32) -> Option<Shape> {
        match &self.screenshots.stage {
            Stage::Picking(session) => Some(session.cursor(x, y)),
            _ => None,
        }
    }

    /// The overlay, if any (for tests and screen readers).
    pub fn capture_session(&self) -> Option<&Session> {
        match &self.screenshots.stage {
            Stage::Picking(session) => Some(session),
            _ => None,
        }
    }

    /// What a screen reader says of the overlay now.
    pub fn capture_spoken(&self) -> Option<String> {
        self.capture_session().map(Session::spoken)
    }

    /// The seconds the countdown shows, while one runs.
    pub fn capture_countdown(&self) -> Option<u32> {
        match self.screenshots.stage {
            Stage::Countdown { shown, .. } => Some(shown),
            _ => None,
        }
    }

    /// The primary screen (the countdown's place).
    fn primary(&self) -> Rect {
        Rect::sized(0, 0, self.screen.0, self.screen.1)
    }

    /// The countdown's second: whether what it shows changed, or the time
    /// is up (the screen is to be taken). The markup's picture goes to the
    /// clipboard once it stays still; a thumbnail lost in a restart is
    /// made again.
    pub(super) fn capture_tick(&mut self, now: Instant) -> bool {
        self.markup_follow(now, false);
        let thumbnail = self.remake_thumbnail();
        self.countdown_tick(now) || thumbnail
    }

    fn countdown_tick(&mut self, now: Instant) -> bool {
        let Stage::Countdown { until, shown, .. } = &mut self.screenshots.stage else { return false };
        if now >= *until {
            let Stage::Countdown { then, .. } = core::mem::take(&mut self.screenshots.stage) else { return false };
            self.screenshots.stage = Stage::Freezing(then);
            return true;
        }
        let left = (*until - now).as_millis().div_ceil(1000) as u32;
        core::mem::replace(shown, left) != left
    }

    /// Draw the overlay alone over the whole of `surface` (it covers
    /// everything): whether there is one.
    pub fn paint_overlay(&self, surface: &mut crate::win32::gfx::Surface) -> bool {
        let Stage::Picking(session) = &self.screenshots.stage else { return false };
        let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
        session.paint(&mut Painter { surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() });
        true
    }

    pub(super) fn paint_capture(&self, p: &mut Painter<'_>) {
        match &self.screenshots.stage {
            Stage::Picking(session) => session.paint(p),
            Stage::Countdown { shown, .. } => capture::paint_countdown(p, self.primary(), *shown, self.panel_scale()),
            _ => {}
        }
    }

    // ── The picture ──────────────────────────────────────────────────────

    /// Where screenshots are saved: Pictures\Screenshots (made if need
    /// be).
    fn screenshots_folder(&self) -> Option<VolPath> {
        let token = self.user.clone().unwrap_or_else(crate::win32::security::Token::legacy);
        let folders = crate::win32::security::profile::Folders::of(&token);
        let mut dir = super::personalise::volume_path(&folders.pictures)?;
        dir.push("Screenshots".into());
        Some(dir)
    }

    /// Take `shot` from the frozen screen: onto the clipboard, into
    /// Pictures\Screenshots (unless the user chose the clipboard alone,
    /// #2442), and a notice with it.
    /// `edit`: then open it in the markup window (#615), which edits a
    /// file: it is saved whatever the user chose.
    pub(super) fn finish_capture(&mut self, frozen: &Frozen, shot: &Shot, edit: bool) {
        let Some(image) = capture::picture(frozen, shot) else { return };
        let png = capture::png_file(&image);
        let sequence = capture::copy_picture(&self.clip_system(), &image, &png);
        let size = format!("{} \u{d7} {}", image.width, image.height);
        let thumbnail = capture::thumbnail(&image, THUMBNAIL);
        if !edit && !self.screenshot_prefs().save {
            let notice = Notice::new(App::screenshots(), "Screenshot copied", &format!("{size}. It is on the clipboard: paste it where you need it."));
            self.post_notice(notice.glyph(Art::Picture).picture(thumbnail).silent());
            return;
        }
        let mut saved = None;
        let notice = match self.save_screenshot(&png, crate::win32::clock::local_now()) {
            Ok((guest, shown)) => {
                self.screenshots.saved = Some(guest.clone());
                self.screenshots.copied = Some((guest.clone(), sequence));
                saved = Some(guest.clone());
                Notice::new(App::screenshots(), "Screenshot copied and saved", &format!("{shown} ({size}). Click to open it."))
                    .action(Action::OpenFile(guest.clone()))
                    .choice("Edit", Action::Edit(guest.clone()))
                    .choice("Copy", Action::CopyPicture(guest.clone()))
                    .choice("Copy path", Action::CopyPath(guest.clone()))
                    .choice("Save as...", Action::SaveAs(guest))
            }
            Err(why) => Notice::new(App::screenshots(), "Screenshot copied", &format!("{size}. It could not be saved: {why}")),
        };
        self.post_notice(notice.glyph(Art::Picture).picture(thumbnail).silent());
        if let (true, Some(path)) = (edit, saved) {
            self.open_markup_with(&path, image);
        }
    }

    /// Save a screenshot's PNG: its guest path, and where it is in words
    /// ("Pictures\Screenshots\Screenshot 2026-12-17 101530.png"), named
    /// by the local time `t` it was taken at; a second one in the same
    /// second is "... 101530 (2).png" (none is written over).
    pub(super) fn save_screenshot(&self, png: &[u8], t: crate::win32::clock::SystemTime) -> Result<(String, String), String> {
        let volume = self.volume.as_ref().ok_or("There is no drive C:.")?;
        let dir = self.screenshots_folder().ok_or("There is no Pictures folder.")?;
        for depth in 1..=dir.len() {
            let part = &dir[..depth];
            if !volume.is_dir(part) {
                volume.create_dir(part)?;
            }
        }
        let stem = capture::file_stem(t.year, t.month, t.day, t.hour, t.minute, t.second);
        let name = volume.unique_name(&dir, &stem, "png");
        let path = join(&dir, &name);
        volume.write(&path, png)?;
        let shown = dir.iter().rev().take(2).rev().chain(core::iter::once(&name)).cloned().collect::<Vec<_>>().join("\\");
        Ok((volume.guest_path(&path), shown))
    }

    /// A screenshot's notice was used: open the file, copy it again, or
    /// save it elsewhere.
    pub(super) fn screenshot_action(&mut self, action: Action) {
        let Some(volume) = self.volume.clone() else { return };
        let path = match &action {
            Action::OpenFile(p) | Action::CopyPicture(p) | Action::CopyPath(p) | Action::SaveAs(p) | Action::Edit(p) => super::personalise::volume_path(p),
            _ => None,
        };
        let Some(path) = path else { return };
        let name = path.last().cloned().unwrap_or_default();
        if !volume.exists(&path) {
            return self.message("Screenshots", &format!("'{name}' is no longer there: it was moved or deleted."));
        }
        match action {
            Action::OpenFile(_) => {
                let ext = super::volume::extension(&name);
                // The program for its kind, else the shell's picture
                // viewer (#616).
                if self.association(&path).is_some() || super::setup::association(&volume, &ext).is_some() || self.viewer_opens(&path) {
                    self.open_path(path, 0);
                } else {
                    // Nothing opens pictures: the folder, with it chosen.
                    let (_, parent) = path.split_last().expect("a file");
                    self.show_requested(crate::win32::explorer::Request::Folder { path: volume.guest_path(parent), select: vec![name] });
                }
            }
            Action::CopyPicture(guest) => match volume.read(&path).ok().and_then(|bytes| capture::from_png(&bytes).map(|image| (image, bytes))) {
                Some((image, png)) => {
                    let sequence = capture::copy_picture(&self.clip_system(), &image, &png);
                    self.screenshots.copied = Some((guest, sequence));
                }
                None => self.message("Screenshots", &format!("'{name}' could not be read as a picture.")),
            },
            Action::Edit(guest) => self.open_markup(&guest),
            Action::CopyPath(guest) => super::launcher::copy_text(&guest),
            Action::SaveAs(_) => {
                let edit = Edit::new(&volume.guest_path(&path), false);
                let text = "Save a copy of the screenshot as (a name ending in .bmp saves a bitmap):";
                self.dialog = Some(self.make_dialog("Save screenshot as", text, DialogKind::SaveAs { from: path, edit, picture: None }));
            }
            _ => {}
        }
    }

    /// Save As's OK: a copy where the user said (PNG, or BMP by its
    /// name), of the file `from` or of the markup's `picture` (a PNG).
    /// Problems are said in the dialog, which stays.
    pub(super) fn save_screenshot_as(&mut self, from: VolPath, text: &str, picture: Option<Vec<u8>>) {
        let Some(volume) = self.volume.clone() else { return };
        let mut target = text.trim().trim_matches('"').to_string();
        let ext = super::volume::extension(&target);
        if ext != "PNG" && ext != "BMP" {
            target.push_str(".png");
        }
        let problem = (|| -> Result<String, String> {
            let path = super::personalise::volume_path(&target).ok_or_else(|| format!("'{target}' is not a full path, such as C:\\My Documents\\picture.png."))?;
            let (name, parent) = path.split_last().ok_or("There is no file name.")?;
            if !volume.is_dir(parent) {
                return Err(format!("The folder '{}' does not exist.", volume.guest_path(parent)));
            }
            if volume.exists(&path) {
                return Err(format!("'{name}' already exists. Choose another name."));
            }
            // (Said in the dialog, which stays for another folder, rather
            // than in a message after which it is gone.)
            if volume.writable() {
                use crate::win32::security::{access, Decision, FileOp};
                let guest = volume.guest_path(&volume.canonical(parent));
                if access::file(&self.acting_token(), FileOp::Write, &volume.guest_path(&path), &|_| false) == Decision::Deny {
                    return Err(format!("Access is denied: you need an administrator's permission to save in {guest}. Choose another folder, such as your Pictures folder."));
                }
            }
            let png = match &picture {
                Some(png) => png.clone(),
                None => volume.read(&from)?,
            };
            let bytes = if super::volume::extension(name) == "BMP" { capture::bmp_file(&capture::from_png(&png).ok_or("The screenshot could not be read.")?) } else { png };
            volume.write(&path, &bytes)?;
            Ok(volume.guest_path(&path))
        })();
        match problem {
            // The markup window edits the new file from now on.
            Ok(guest) => {
                if let (Some(_), Some(editor)) = (&picture, self.screenshots.markup.as_mut()) {
                    editor.saved(Some(&guest));
                }
            }
            Err(why) => {
                let edit = Edit::new(&target, false);
                let dialog: Dialog = self.make_dialog("Save screenshot as", &why, DialogKind::SaveAs { from, edit, picture });
                self.dialog = Some(dialog);
            }
        }
    }

    // ── Markup (#615) ────────────────────────────────────────────────────

    /// The markup's tools, colours and widths, kept for next time.
    pub fn markup_prefs(&self) -> markup::Prefs {
        registry::query(&self.capture_key(), "Markup").map_or_else(markup::Prefs::default, |(_, data)| markup::Prefs::parse(String::from_utf8_lossy(&data).trim_end_matches('\0')))
    }

    fn save_markup_prefs(&self, prefs: markup::Prefs) {
        if self.markup_prefs() != prefs {
            registry::set(&self.capture_key(), "Markup", REG_SZ, prefs.to_text().as_bytes());
            registry::flush();
        }
    }

    /// The markup window, when open.
    pub fn markup(&self) -> Option<&Editor> {
        self.screenshots.markup.as_deref()
    }

    pub fn markup_focused(&self) -> bool {
        self.screenshots.markup_focus && self.screenshots.markup.is_some()
    }

    /// Open the picture file `guest` in the markup window.
    pub fn open_markup(&mut self, guest: &str) {
        let Some(volume) = self.volume.clone() else { return };
        let Some(path) = super::personalise::volume_path(guest) else { return };
        let name = path.last().cloned().unwrap_or_default();
        match volume.read(&path).ok().and_then(|bytes| capture::from_file(&bytes)) {
            Some(image) => self.open_markup_with(guest, image),
            None => self.message("Screenshots", &format!("'{name}' could not be read as a picture.")),
        }
    }

    /// The markup window over `image`, the file `guest`: in front, with
    /// the keyboard. One at a time: one with changes is not closed for
    /// another.
    pub(super) fn open_markup_with(&mut self, guest: &str, image: crate::win32::gfx::Surface) {
        if self.secure_shown() {
            return;
        }
        self.menu = None;
        self.commit_rename();
        self.taskmgr_focus = false;
        self.screenshots.markup_focus = true;
        self.viewer.focus = false;
        self.viewer.over_markup = false;
        if let Some(open) = &mut self.screenshots.markup {
            if open.path.eq_ignore_ascii_case(guest) || open.doc.dirty() {
                if !open.path.eq_ignore_ascii_case(guest) {
                    open.message = Some(format!("Save or close {} first to edit another picture.", open.name()));
                }
                return;
            }
        }
        let editor = Editor::new(image, guest, self.markup_prefs(), self.screen, crate::win32::user::taskbar_height(), self.panel_scale());
        // The clipboard follows it while it holds this picture.
        self.screenshots.copied_version = editor.doc.version();
        self.screenshots.changed_at = None;
        self.screenshots.markup = Some(Box::new(editor));
    }

    /// Close the markup window (what was not saved is gone).
    pub fn close_markup(&mut self) {
        self.markup_follow(crate::shell::now(), true);
        let open = self.screenshots.markup.is_some();
        if let Some(editor) = self.screenshots.markup.take() {
            self.save_markup_prefs(editor.prefs);
        }
        let had_keyboard = core::mem::take(&mut self.screenshots.markup_focus) && open;
        self.shell_window_closed(had_keyboard);
    }

    /// The clipboard takes the markup's picture while it still holds this
    /// one (Snipping Tool's "automatically copy changes"), once it has
    /// stayed still a moment (`now`: at once).
    fn markup_follow(&mut self, now: Instant, at_once: bool) {
        let clipboard = self.clip_system();
        let Some(editor) = self.screenshots.markup.as_mut() else { return };
        let version = editor.doc.version();
        if version == self.screenshots.copied_version || editor.dragging() {
            return;
        }
        let since = *self.screenshots.changed_at.get_or_insert(now);
        if !at_once && now.duration_since(since) < FOLLOW {
            return;
        }
        self.screenshots.changed_at = None;
        self.screenshots.copied_version = version;
        let ours = self.screenshots.copied.as_ref().filter(|(path, sequence)| path.eq_ignore_ascii_case(&editor.path) && *sequence == capture::clipboard_sequence(&clipboard)).map(|c| c.1);
        if let Some(earlier) = ours {
            let image = editor.doc.picture().clone();
            let sequence = capture::copy_picture(&clipboard, &image, &capture::png_file(&image));
            self.screenshots.copied = Some((editor.path.clone(), sequence));
            // One item in clipboard history for the picture, as it is now
            // (#632), not one per pause in the editing.
            self.clip_replaces(earlier, sequence);
        }
    }

    /// What a step of the markup window came to.
    fn markup_outcome(&mut self, outcome: markup::Outcome) -> bool {
        let clipboard = self.clip_system();
        let Some(editor) = self.screenshots.markup.as_mut() else { return false };
        if editor.doc.version() != self.screenshots.copied_version && self.screenshots.changed_at.is_none() {
            self.screenshots.changed_at = Some(crate::shell::now());
        }
        match outcome {
            markup::Outcome::Nothing => return false,
            markup::Outcome::Redraw => {}
            markup::Outcome::Copy => {
                let image = editor.finished().clone();
                let sequence = capture::copy_picture(&clipboard, &image, &capture::png_file(&image));
                self.screenshots.copied = Some((editor.path.clone(), sequence));
                self.screenshots.copied_version = editor.doc.version();
                self.screenshots.changed_at = None;
            }
            markup::Outcome::Save => self.save_markup(),
            markup::Outcome::SaveAs => {
                let image = editor.finished().clone();
                let png = capture::png_file(&image);
                let guest = editor.path.clone();
                let Some(from) = super::personalise::volume_path(&guest) else { return true };
                let edit = Edit::new(&guest, false);
                let text = "Save the edited screenshot as (a name ending in .bmp saves a bitmap):";
                self.dialog = Some(self.make_dialog("Save screenshot as", text, DialogKind::SaveAs { from, edit, picture: Some(png) }));
            }
            markup::Outcome::Close => self.close_markup(),
        }
        true
    }

    /// Save over the file (a PNG, or a BMP by its name); then close when
    /// that was asked. The notices of the file show it as it is now.
    fn save_markup(&mut self) {
        let Some(volume) = self.volume.clone() else { return };
        let Some(editor) = self.screenshots.markup.as_mut() else { return };
        let image = editor.finished().clone();
        let guest = editor.path.clone();
        let result = super::personalise::volume_path(&guest).ok_or_else(|| format!("'{guest}' is not a full path.")).and_then(|path| {
            let bytes = if super::volume::extension(&guest) == "BMP" { capture::bmp_file(&image) } else { capture::png_file(&image) };
            volume.write(&path, &bytes)
        });
        match result {
            Ok(()) => {
                editor.saved(None);
                let closing = core::mem::take(&mut editor.closing);
                self.notify.board.set_picture(&guest, Some(capture::thumbnail(&image, THUMBNAIL)));
                let size = format!("{} \u{d7} {}", image.width, image.height);
                self.notify.board.set_text(&guest, |text| with_size(text, &size));
                self.notify.board.dirty = true;
                if closing {
                    self.close_markup();
                }
            }
            Err(why) => {
                editor.closing = false;
                let name = guest.rsplit('\\').next().unwrap_or(&guest).to_string();
                self.message("Screenshots", &format!("'{name}' could not be saved: {why} Use Save as to save it elsewhere."));
            }
        }
    }

    /// A press: the markup window's when it is over it (it is on top of
    /// the other windows); elsewhere it no longer has the keyboard.
    pub(super) fn markup_down(&mut self, x: i32, y: i32, left: bool) -> Option<PointerOutcome> {
        if !self.screenshots.markup.as_ref()?.rect.contains(x, y) {
            self.screenshots.markup_focus = false;
            return None;
        }
        self.screenshots.markup_focus = true;
        self.viewer.focus = false;
        self.viewer.over_markup = false;
        self.taskmgr_focus = false;
        self.commit_rename();
        let editor = self.screenshots.markup.as_mut()?;
        let outcome = editor.pointer_down(x, y, left);
        self.markup_outcome(outcome);
        Some(PointerOutcome::Handled)
    }

    /// The pointer let go while the window has it (a drag).
    pub(super) fn markup_up(&mut self, x: i32, y: i32) -> Option<PointerOutcome> {
        let editor = self.screenshots.markup.as_mut().filter(|e| e.dragging())?;
        let outcome = editor.pointer_up(x, y);
        self.markup_outcome(outcome);
        Some(PointerOutcome::Handled)
    }

    /// Motion: the window's while it drags, or over it (with no menu or
    /// dialog over it).
    pub(super) fn markup_move(&mut self, x: i32, y: i32, over_free: bool) -> Option<bool> {
        let editor = self.screenshots.markup.as_mut()?;
        if !editor.dragging() && !(over_free && editor.rect.contains(x, y)) {
            return None;
        }
        let outcome = editor.pointer_move(x, y);
        self.window_moved = editor.moving_window();
        Some(self.markup_outcome(outcome))
    }

    pub(super) fn markup_cursor(&self, x: i32, y: i32) -> Option<Shape> {
        let editor = self.screenshots.markup.as_ref()?;
        (editor.dragging() || editor.rect.contains(x, y)).then(|| editor.cursor(x, y))
    }

    /// The wheel over the markup window (its zoom and scroll, #631).
    pub(super) fn markup_wheel(&mut self, x: i32, y: i32, lines: i32, mods: Mods) -> bool {
        let Some(editor) = self.screenshots.markup.as_mut() else { return false };
        let outcome = editor.wheel(x, y, lines, mods);
        self.markup_outcome(outcome)
    }

    /// A key while the markup window has the keyboard.
    pub(super) fn markup_key(&mut self, key: Key, mods: Mods) -> bool {
        let Some(editor) = self.screenshots.markup.as_mut() else { return false };
        let outcome = editor.key(key, mods);
        self.markup_outcome(outcome);
        true
    }

    /// The modifiers now (Shift while drawing constrains the shape).
    pub fn modifiers(&mut self, mods: Mods) -> bool {
        self.screenshots.markup.as_mut().is_some_and(|e| e.set_mods(mods))
    }

    pub(super) fn paint_markup(&self, p: &mut Painter<'_>) {
        if let Some(editor) = &self.screenshots.markup {
            editor.paint(p, self.markup_focused());
        }
    }

    /// What a screen reader says of the markup window.
    pub fn markup_spoken(&self) -> Option<String> {
        self.markup().map(Editor::spoken)
    }

    /// A screenshot's notice that lost its thumbnail in a restart gets it
    /// again from its file (one a call, newest first; a file gone is not
    /// tried again). Whether one did.
    fn remake_thumbnail(&mut self) -> bool {
        let Some(volume) = self.volume.clone() else { return false };
        let tried = &self.screenshots.thumbnails_tried;
        let Some(guest) = self.notify.board.list.iter().filter(|n| n.app.id == super::notice::SCREENSHOTS && n.picture.is_none()).filter_map(|n| n.file()).find(|f| !tried.iter().any(|t| t == f)).map(str::to_string) else {
            return false;
        };
        self.screenshots.thumbnails_tried.push(guest.clone());
        let Some(image) = super::personalise::volume_path(&guest).and_then(|path| volume.read(&path).ok()).and_then(|bytes| capture::from_file(&bytes)) else {
            return false;
        };
        self.notify.board.set_picture(&guest, Some(capture::thumbnail(&image, THUMBNAIL)))
    }
}

/// The notice's actions that are a screenshot's.
pub fn is_screenshot_action(action: &Action) -> bool {
    matches!(action, Action::OpenFile(_) | Action::CopyPicture(_) | Action::CopyPath(_) | Action::SaveAs(_) | Action::Edit(_))
}

/// The launcher's "Take a screenshot" (#586): how, and after how long.
pub fn launcher_after(mode: Option<Mode>) -> After {
    match mode {
        Some(Mode::Screen) => After::AllScreens,
        mode => After::Pick(mode),
    }
}

/// A screenshot notice's `text` ("... (411 × 420). Click to open it.")
/// with its picture's size made `size` (it was cropped).
fn with_size(text: &str, size: &str) -> String {
    let Some(open) = text.rfind(" (") else { return text.to_string() };
    let Some(close) = text[open..].find(')').map(|at| open + at) else { return text.to_string() };
    if !text[open + 2..close].contains('\u{d7}') {
        return text.to_string();
    }
    format!("{} ({size}){}", &text[..open], &text[close + 1..])
}

#[cfg(test)]
mod tests {
    use super::with_size;

    #[test]
    fn a_cropped_screenshots_notice_says_its_new_size() {
        assert_eq!(
            with_size("Pictures\\Screenshots\\Shot (1).png (411 \u{d7} 420). Click to open it.", "280 \u{d7} 404"),
            "Pictures\\Screenshots\\Shot (1).png (280 \u{d7} 404). Click to open it."
        );
        // Not a size: left alone.
        assert_eq!(with_size("Saved (draft). Click.", "1 \u{d7} 1"), "Saved (draft). Click.");
    }
}
