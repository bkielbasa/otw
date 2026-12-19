//! The Personalisation page of the Settings window: the desktop's
//! background. OTW's own backgrounds (gradients and colours), a picture
//! from the user's drives (Browse…, a chooser in the page), how it fits
//! the screen and the colour round it, with a preview of the desktop.
//!
//! The page changes nothing itself: it gives [`Outcome`]s for the shell
//! (which keeps the choice as the user's, shows it at once and draws the
//! preview). Layout and behaviour are plain functions of its state;
//! drawing is last.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use super::icons::{self, Builtin};
use super::volume::{Entry, VolPath};
use super::{fit, with_clip, Key, Mods};
use crate::win32::gfx::{Rect, Surface};
use crate::win32::theme;
use crate::win32::user::Painter;
use crate::win32::wallpaper::{Fit, Wallpaper, COLOURS, FITS, PRESETS};

const BUTTON_H: i32 = 23;
const TILE_W: i32 = 64;
const TILE_H: i32 = 40;
const SWATCH: i32 = 22;
const GAP: i32 = 8;
const ROW: i32 = 22;
/// The looks to choose from, as the page names them.
const LOOKS: [(theme::Mode, &str); 2] = [(theme::Mode::Light, "Light"), (theme::Mode::Dark, "Dark")];
/// The preview's width (its height follows the screen's shape).
pub const PREVIEW_W: i32 = 200;

/// What a click or key asks the shell to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    /// Show this background and keep it as the user's.
    Apply(Wallpaper),
    /// Open the chooser (at the user's pictures).
    Browse,
    /// The chooser goes to this folder.
    Open(VolPath),
    /// The chooser goes to the folder above.
    Up,
    /// This picture is the background.
    Choose(VolPath),
    /// The system's look (#552): light or dark.
    Look(theme::Mode),
}

/// What is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Preset(usize),
    Browse,
    Remove,
    Fit(Fit),
    Colour(usize),
    /// Light or dark (#552).
    Look(theme::Mode),
    /// The chooser's parts.
    Up,
    Cancel,
    Entry(usize),
}

/// Browse…'s chooser: a folder's subfolders and pictures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chooser {
    pub folder: VolPath,
    /// The folder's name as shown (`C:\Users\...`).
    pub title: String,
    pub entries: Vec<Entry>,
    pub scroll: usize,
    /// There is a folder above it.
    pub can_go_up: bool,
}

pub struct Page {
    pub rect: Rect,
    pub wallpaper: Wallpaper,
    /// The desktop as it would look, small (made by the shell).
    pub preview: Option<Surface>,
    pub chooser: Option<Chooser>,
    /// What the last change did (or why it did not).
    pub message: Option<String>,
}

impl Page {
    pub fn new(rect: Rect, wallpaper: Wallpaper) -> Self {
        Self { rect, wallpaper, preview: None, chooser: None, message: None }
    }

    /// The preview's size for a screen of `screen`.
    pub fn preview_size(screen: (i32, i32)) -> (i32, i32) {
        (PREVIEW_W, (PREVIEW_W * screen.1.max(1) / screen.0.max(1)).clamp(40, 200))
    }

    // ── Layout ───────────────────────────────────────────────────────────

    fn left(&self) -> i32 {
        self.rect.left + 18
    }

    fn top(&self) -> i32 {
        self.rect.top + 14
    }

    pub fn preview_rect(&self) -> Rect {
        let (w, h) = self.preview.as_ref().map(|p| (p.width, p.height)).unwrap_or((PREVIEW_W, PREVIEW_W * 3 / 4));
        Rect::sized(self.left(), self.top() + 44, w, h)
    }

    pub fn browse_rect(&self) -> Rect {
        let preview = self.preview_rect();
        Rect::sized(preview.right + 18, preview.top + 40, 96, BUTTON_H)
    }

    pub fn remove_rect(&self) -> Rect {
        let browse = self.browse_rect();
        Rect::sized(browse.right + GAP, browse.top, 96, BUTTON_H)
    }

    /// Where the backgrounds' row starts.
    fn presets_top(&self) -> i32 {
        self.preview_rect().bottom + 38
    }

    /// OTW's backgrounds: the gradients on one row, the colours on the
    /// next.
    pub fn preset_rect(&self, index: usize) -> Option<Rect> {
        let preset = PRESETS.get(index)?;
        let gradients = PRESETS.iter().filter(|p| p.is_gradient()).count();
        let (row, column) = if preset.is_gradient() { (0, index) } else { (1, index - gradients) };
        Some(Rect::sized(self.left() + column as i32 * (TILE_W + GAP), self.presets_top() + row * (TILE_H + GAP), TILE_W, TILE_H))
    }

    fn fits_top(&self) -> i32 {
        self.presets_top() + 2 * (TILE_H + GAP) + 26
    }

    pub fn fit_rect(&self, fit: Fit) -> Rect {
        let index = FITS.iter().position(|&f| f == fit).unwrap_or(0) as i32;
        Rect::sized(self.left() + index * 76, self.fits_top(), 72, BUTTON_H)
    }

    fn colours_top(&self) -> i32 {
        self.fits_top() + BUTTON_H + 30
    }

    pub fn colour_rect(&self, index: usize) -> Option<Rect> {
        (index < COLOURS.len()).then(|| Rect::sized(self.left() + index as i32 * (SWATCH + GAP), self.colours_top(), SWATCH, SWATCH))
    }

    fn looks_top(&self) -> i32 {
        self.colours_top() + SWATCH + 34
    }

    /// The look's choices: Light, then Dark.
    pub fn look_rect(&self, mode: theme::Mode) -> Rect {
        let index = LOOKS.iter().position(|&(m, _)| m == mode).unwrap_or(0) as i32;
        Rect::sized(self.left() + index * 76, self.looks_top(), 72, BUTTON_H)
    }

    // The chooser.

    pub fn up_rect(&self) -> Rect {
        Rect::sized(self.rect.right - 18 - 70, self.top() + 34, 70, BUTTON_H)
    }

    pub fn list_rect(&self) -> Rect {
        let top = self.top() + 66;
        Rect::new(self.left(), top, self.rect.right - 18, (self.rect.bottom - 52).max(top + ROW))
    }

    pub fn cancel_rect(&self) -> Rect {
        Rect::sized(self.rect.right - 18 - 90, self.rect.bottom - 14 - BUTTON_H, 90, BUTTON_H)
    }

    pub fn visible_rows(&self) -> usize {
        (self.list_rect().height() / ROW).max(1) as usize
    }

    pub fn entry_rect(&self, index: usize) -> Option<Rect> {
        let chooser = self.chooser.as_ref()?;
        let row = index.checked_sub(chooser.scroll)?;
        if row >= self.visible_rows() || index >= chooser.entries.len() {
            return None;
        }
        let list = self.list_rect();
        Some(Rect::sized(list.left, list.top + row as i32 * ROW, list.width(), ROW))
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        if let Some(chooser) = &self.chooser {
            if self.cancel_rect().contains(x, y) {
                return Some(Hit::Cancel);
            }
            if chooser.can_go_up && self.up_rect().contains(x, y) {
                return Some(Hit::Up);
            }
            return (chooser.scroll..chooser.entries.len()).find(|&i| self.entry_rect(i).is_some_and(|r| r.contains(x, y))).map(Hit::Entry);
        }
        if self.browse_rect().contains(x, y) {
            return Some(Hit::Browse);
        }
        if !self.wallpaper.image.is_empty() && self.remove_rect().contains(x, y) {
            return Some(Hit::Remove);
        }
        if let Some(index) = (0..PRESETS.len()).find(|&i| self.preset_rect(i).is_some_and(|r| r.contains(x, y))) {
            return Some(Hit::Preset(index));
        }
        if let Some(&fit) = FITS.iter().find(|&&f| self.fit_rect(f).contains(x, y)) {
            return Some(Hit::Fit(fit));
        }
        if let Some(&(mode, _)) = LOOKS.iter().find(|&&(m, _)| self.look_rect(m).contains(x, y)) {
            return Some(Hit::Look(mode));
        }
        (0..COLOURS.len()).find(|&i| self.colour_rect(i).is_some_and(|r| r.contains(x, y))).map(Hit::Colour)
    }

    // ── Behaviour ────────────────────────────────────────────────────────

    /// The background with one thing changed, for the shell to apply.
    fn with(&self, change: impl FnOnce(&mut Wallpaper)) -> Outcome {
        let mut wallpaper = self.wallpaper.clone();
        change(&mut wallpaper);
        if wallpaper == self.wallpaper {
            return Outcome::Nothing;
        }
        Outcome::Apply(wallpaper)
    }

    /// The chooser shows `folder` (from the shell, which lists it).
    pub fn show_folder(&mut self, folder: VolPath, title: String, entries: Vec<Entry>, can_go_up: bool) {
        self.chooser = Some(Chooser { folder, title, entries, scroll: 0, can_go_up });
    }

    pub fn wheel(&mut self, lines: i32) {
        let visible = self.visible_rows();
        if let Some(chooser) = &mut self.chooser {
            let max = chooser.entries.len().saturating_sub(visible) as i32;
            chooser.scroll = (chooser.scroll as i32 - lines * 3).clamp(0, max.max(0)) as usize;
        }
    }

    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        match self.hit(x, y) {
            None => Outcome::Nothing,
            Some(Hit::Preset(index)) => {
                let preset = &PRESETS[index];
                self.with(|w| {
                    w.image.clear();
                    w.preset = Some(preset.name);
                    // A plain colour is also the colour round a picture.
                    if !preset.is_gradient() {
                        w.colour = preset.top;
                    }
                })
            }
            Some(Hit::Browse) => Outcome::Browse,
            Some(Hit::Remove) => self.with(|w| w.image.clear()),
            Some(Hit::Fit(fit)) => self.with(|w| w.fit = fit),
            Some(Hit::Colour(index)) => self.with(|w| {
                w.colour = COLOURS[index];
                // Without a picture, the colour is the background.
                if w.image.is_empty() {
                    w.preset = None;
                }
            }),
            // (The one in use already: nothing.)
            Some(Hit::Look(mode)) if mode == theme::mode() => Outcome::Nothing,
            Some(Hit::Look(mode)) => Outcome::Look(mode),
            Some(Hit::Cancel) => {
                self.chooser = None;
                Outcome::Redraw
            }
            Some(Hit::Up) => Outcome::Up,
            Some(Hit::Entry(index)) => {
                let Some(chooser) = &self.chooser else { return Outcome::Nothing };
                let entry = &chooser.entries[index];
                let mut path = chooser.folder.clone();
                path.push(entry.name.clone());
                if entry.is_dir {
                    Outcome::Open(path)
                } else {
                    Outcome::Choose(path)
                }
            }
        }
    }

    pub fn key(&mut self, key: Key, _mods: Mods) -> Outcome {
        if self.chooser.is_some() && key == Key::Escape {
            self.chooser = None;
            return Outcome::Redraw;
        }
        Outcome::Nothing
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub fn paint(&self, p: &mut Painter<'_>) {
        let r = self.rect;
        p.fill(r, theme::surface());
        let (left, top) = (self.left(), self.top());
        let width = r.right - 18 - left;
        if let Some(chooser) = &self.chooser {
            return self.paint_chooser(p, chooser);
        }
        p.utext(left, top, "Personalisation", theme::text(), true);
        p.utext(left, top + 18, &fit("The desktop's background: one of OTW's, or a picture of yours.", width), theme::text_dim(), false);
        // The preview, framed like a screen.
        let preview = self.preview_rect();
        theme::outline(p, preview.inflate(1, 1), theme::border());
        match &self.preview {
            Some(image) => draw_surface(p, image, preview.left, preview.top),
            None => p.fill(preview, theme::desktop()),
        }
        // The picture.
        let info = preview.right + 18;
        p.utext(info, preview.top, "Picture", theme::text(), true);
        let name = if self.wallpaper.image.is_empty() { "None".to_string() } else { self.wallpaper.image.clone() };
        p.utext(info, preview.top + 18, &fit(&name, r.right - 18 - info), theme::text_dim(), false);
        paint_button(p, self.browse_rect(), "Browse...", true);
        if !self.wallpaper.image.is_empty() {
            paint_button(p, self.remove_rect(), "Remove", false);
        }
        if let Some(message) = &self.message {
            p.utext(info, self.browse_rect().bottom + 12, &fit(message, r.right - 18 - info), theme::text_dim(), false);
        }
        // OTW's backgrounds.
        p.utext(left, self.presets_top() - 20, "Backgrounds", theme::text(), true);
        for (index, preset) in PRESETS.iter().enumerate() {
            let Some(tile) = self.preset_rect(index) else { continue };
            for y in tile.top..tile.bottom {
                p.hline(tile.left, tile.right, y, crate::win32::wallpaper::blend(preset.top, preset.bottom, y - tile.top, tile.height()));
            }
            let chosen = self.wallpaper.image.is_empty() && self.wallpaper.preset == Some(preset.name);
            theme::outline(p, tile.inflate(2, 2), if chosen { theme::accent() } else { theme::surface() });
            theme::outline(p, tile, theme::border());
        }
        // How the picture fits.
        p.utext(left, self.fits_top() - 20, "Fit", theme::text(), true);
        for fit_mode in FITS {
            paint_choice(p, self.fit_rect(fit_mode), fit_mode.label(), self.wallpaper.fit == fit_mode);
        }
        p.utext(left, self.colours_top() - 20, "Colour round the picture", theme::text(), true);
        for (index, &colour) in COLOURS.iter().enumerate() {
            let Some(swatch) = self.colour_rect(index) else { continue };
            p.fill(swatch, colour);
            theme::outline(p, swatch, theme::border());
            if self.wallpaper.colour == colour && (self.wallpaper.preset.is_none() || !self.wallpaper.image.is_empty()) {
                theme::outline(p, swatch.inflate(2, 2), theme::accent());
            }
        }
        // The look: the shell's, and that of programs that follow it.
        p.utext(left, self.looks_top() - 20, "Colours: the shell and apps", theme::text(), true);
        for (mode, label) in LOOKS {
            paint_choice(p, self.look_rect(mode), label, theme::mode() == mode);
        }
    }

    fn paint_chooser(&self, p: &mut Painter<'_>, chooser: &Chooser) {
        let (left, top) = (self.left(), self.top());
        let width = self.rect.right - 18 - left;
        p.utext(left, top, "Choose a picture", theme::text(), true);
        p.utext(left, top + 18, &fit("BMP, PNG and JPEG pictures, and folders.", width), theme::text_dim(), false);
        p.utext(left, top + 40, &fit(&chooser.title, width - 90), theme::text(), false);
        if chooser.can_go_up {
            paint_button(p, self.up_rect(), "Up", false);
        }
        let list = self.list_rect();
        p.fill(list, theme::well());
        theme::outline(p, list, theme::border());
        with_clip(p, list, |p| {
            if chooser.entries.is_empty() {
                p.utext(list.left + 10, list.top + 6, "No pictures or folders here.", theme::text_dim(), false);
            }
            for index in chooser.scroll..chooser.entries.len() {
                let Some(row) = self.entry_rect(index) else { break };
                let entry = &chooser.entries[index];
                let icon = if entry.is_dir { Builtin::Folder } else { Builtin::Picture };
                icons::draw(p, &icons::builtin(icon), row.left + 6, row.top + 3, 16, false);
                p.utext(row.left + 28, row.top + (ROW - 13) / 2, &fit(&entry.name, row.width() - 34), theme::text(), false);
            }
        });
        paint_button(p, self.cancel_rect(), "Cancel", false);
    }
}

/// A picture's pixels at (x, y).
fn draw_surface(p: &mut Painter<'_>, image: &Surface, x: i32, y: i32) {
    for dy in 0..image.height {
        let row = &image.pixels[(dy * image.width) as usize..((dy + 1) * image.width) as usize];
        for (dx, &colour) in row.iter().enumerate() {
            p.pixel(x + dx as i32, y + dy, colour);
        }
    }
}

fn paint_button(p: &mut Painter<'_>, rect: Rect, label: &str, default: bool) {
    if default {
        theme::rounded(p, rect, 4, theme::accent_strong());
    } else {
        theme::rounded_box(p, rect, 4, theme::raised(), theme::border());
    }
    let text = String::from(label);
    p.utext(rect.left + (rect.width() - glyphs::width(&text)) / 2, rect.top + (rect.height() - 13) / 2, &text, if default { 0xFFFFFF } else { theme::text() }, false);
}

/// One of a row of choices, the chosen one marked.
fn paint_choice(p: &mut Painter<'_>, rect: Rect, label: &str, chosen: bool) {
    if chosen {
        theme::rounded(p, rect, 4, theme::selection());
    } else {
        theme::rounded_box(p, rect, 4, theme::raised(), theme::border());
    }
    let text = String::from(label);
    p.utext(rect.left + (rect.width() - glyphs::width(&text)) / 2, rect.top + (rect.height() - 13) / 2, &text, theme::text(), chosen);
}

// ── The shell's side ─────────────────────────────────────────────────────

use super::settings::Section;
use super::volume::Volume;
use super::Shell;
use crate::win32::security::{profile::Folders, Token};
use crate::win32::wallpaper;

/// How often the shell looks whether a program changed the look.
const LOOK_POLL: std::time::Duration = std::time::Duration::from_millis(500);

/// A picture decoded for the background, kept to render it again (a
/// change of fit or colour) without reading it anew, when not much larger
/// than the screen.
pub(super) struct Picture {
    pub path: String,
    pub pixels: Option<Surface>,
}

/// The volume path of a Windows path (`C:\A\B`, `D:\A`).
pub fn volume_path(guest: &str) -> Option<VolPath> {
    let guest = guest.trim().trim_matches('"');
    let bytes = guest.as_bytes();
    if bytes.len() < 2 || bytes[1] != b':' || !bytes[0].is_ascii_alphabetic() {
        return None;
    }
    let letter = bytes[0].to_ascii_uppercase();
    let mut path: VolPath = Vec::new();
    if letter != b'C' {
        path.push(format!("{}:", letter as char));
    }
    path.extend(guest[2..].split(['\\', '/']).filter(|p| !p.is_empty()).map(str::to_string));
    Some(path)
}

impl Shell {
    /// The background on the desktop.
    pub fn wallpaper(&self) -> &Wallpaper {
        &self.wallpaper
    }

    /// The registry key of the user the desktop is for (`HKEY_USERS\<SID>`).
    fn wallpaper_hkcu(&self) -> String {
        self.user.clone().unwrap_or_else(Token::legacy).hkcu().join("\\")
    }

    /// The user's look, as they kept it (at log-on, and at the start).
    pub(super) fn load_look(&mut self) {
        theme::set_mode(theme::saved(&self.wallpaper_hkcu()));
        self.look_checked = None;
    }

    /// Switch the system to `mode` (the Dark mode tile, Personalisation):
    /// the shell and window frames draw in it from now on, it is kept as
    /// the user's, and programs are told (WM_SETTINGCHANGE
    /// "ImmersiveColorSet").
    pub(super) fn set_look(&mut self, mode: theme::Mode) {
        theme::apply(&self.wallpaper_hkcu(), mode);
    }

    /// A program wrote the user's choice (`AppsUseLightTheme` and
    /// `SystemUsesLightTheme`): Windows follows it at once, and tells
    /// every program, as a Settings change does (measured:
    /// `scripts/windows-oracle/theme552.c`). Looked at now and then.
    /// Returns whether the look changed.
    pub(super) fn poll_look(&mut self, now: std::time::Instant) -> bool {
        if self.look_checked.is_some_and(|at| now.saturating_duration_since(at) < LOOK_POLL) {
            return false;
        }
        self.look_checked = Some(now);
        let saved = theme::saved(&self.wallpaper_hkcu());
        saved != theme::mode() && theme::apply(&self.wallpaper_hkcu(), saved)
    }

    /// The user's background, as they kept it (at log-on, and at the
    /// start).
    pub(super) fn load_wallpaper(&mut self) {
        let wallpaper = Wallpaper::load(&self.wallpaper_hkcu());
        self.show_wallpaper(wallpaper);
    }

    /// Show `wallpaper` and keep it as the user's.
    pub fn set_wallpaper(&mut self, wallpaper: Wallpaper) {
        wallpaper.save(&self.wallpaper_hkcu());
        self.show_wallpaper(wallpaper);
    }

    /// Show `wallpaper` (not kept): the background is made for the screen
    /// once, here.
    fn show_wallpaper(&mut self, wallpaper: Wallpaper) {
        self.wallpaper = wallpaper.clone();
        self.render_wallpaper();
        wallpaper::publish(Some(wallpaper));
        self.wallpaper_generation = wallpaper::generation();
    }

    /// The picture's pixels (None: none, or not readable), from the one
    /// kept if it is the same picture.
    fn picture(&mut self, path: &str) -> Option<Surface> {
        if path.is_empty() {
            self.picture = None;
            return None;
        }
        if let Some(kept) = self.picture.as_ref().filter(|p| p.path.eq_ignore_ascii_case(path) && p.pixels.is_some()) {
            return kept.pixels.clone();
        }
        let pixels = volume_path(path)
            .and_then(|at| self.volume.as_ref()?.read(&at).ok())
            .and_then(|bytes| wallpaper::decode(&bytes));
        // Keep it only when it is not much larger than the screen.
        let area = (self.screen.0 as i64 * self.screen.1 as i64).max(1);
        let small = pixels.as_ref().is_some_and(|p| (p.width as i64 * p.height as i64) <= 4 * area);
        self.picture = Some(Picture { path: path.to_string(), pixels: if small { pixels.clone() } else { None } });
        pixels
    }

    /// Make the background (and the page's preview) for the screen.
    pub(super) fn render_wallpaper(&mut self) {
        let wallpaper = self.wallpaper.clone();
        let image = self.picture(&wallpaper.image);
        let (width, height) = self.screen;
        self.wallpaper_view = Some(wallpaper::render(&wallpaper, image.as_ref(), width, height));
        self.wallpaper_unreadable = !wallpaper.image.is_empty() && image.is_none();
        let screen = self.screen;
        if let Some(page) = self.settings.as_mut().and_then(|w| w.personalise.as_mut()) {
            let (pw, ph) = Page::preview_size(screen);
            page.preview = Some(wallpaper::render(&wallpaper, image.as_ref(), pw, ph));
            page.wallpaper = wallpaper.clone();
            page.message = (!wallpaper.image.is_empty() && image.is_none()).then(|| "The picture could not be read.".to_string());
        }
    }

    /// A program set the background (SPI_SETDESKWALLPAPER): show it.
    /// Returns whether it did.
    pub(super) fn poll_wallpaper(&mut self) -> bool {
        let Some((wallpaper, keep, generation)) = wallpaper::requested_since(self.wallpaper_generation) else {
            return false;
        };
        self.wallpaper_generation = generation;
        if keep {
            self.set_wallpaper(wallpaper);
        } else {
            self.show_wallpaper(wallpaper);
        }
        true
    }

    /// The Personalisation page, made when shown.
    pub(super) fn show_personalise(&mut self) {
        let wallpaper = self.wallpaper.clone();
        let window = self.settings_window(Section::Personalise);
        if window.personalise.is_none() {
            window.personalise = Some(Page::new(window.content_rect(), wallpaper));
        }
        self.render_wallpaper();
    }

    /// The picture at `path` (on the shell's volume) is the background.
    pub(super) fn set_wallpaper_picture(&mut self, path: &VolPath) {
        let Some(volume) = &self.volume else { return };
        let mut wallpaper = self.wallpaper.clone();
        wallpaper.image = volume.guest_path(path);
        self.set_wallpaper(wallpaper);
        if self.wallpaper_unreadable {
            self.show_message("Desktop background", "The picture could not be read: OTW shows BMP, PNG and JPEG pictures.");
        }
    }

    /// Where Browse… starts: the user's Pictures, else their documents,
    /// else drive C:.
    fn pictures_folder(&self) -> VolPath {
        let token = self.user.clone().unwrap_or_else(Token::legacy);
        let folders = Folders::of(&token);
        let volume = self.volume.as_ref();
        for folder in [&folders.pictures, &folders.documents] {
            if let Some(path) = volume_path(folder).filter(|p| volume.is_some_and(|v| v.is_dir(p))) {
                return path;
            }
        }
        Vec::new()
    }

    /// The chooser shows `folder`: its subfolders and pictures.
    fn browse_to(&mut self, folder: VolPath) {
        let Some(volume) = self.volume.clone() else { return };
        let folder = Volume::normalize(folder);
        let entries = match volume.list(&folder) {
            Ok(entries) => entries.into_iter().filter(|e| e.is_dir || wallpaper::is_picture(&e.name)).collect(),
            Err(error) => {
                if let Some(page) = self.settings.as_mut().and_then(|w| w.personalise.as_mut()) {
                    page.message = Some(error);
                }
                return;
            }
        };
        let title = if Volume::is_computer(&folder) { "My Computer".to_string() } else { volume.guest_path(&folder) };
        let can_go_up = volume.parent(&folder).is_some();
        // A folder's parent may be My Computer.
        if let Some(page) = self.settings.as_mut().and_then(|w| w.personalise.as_mut()) {
            page.show_folder(folder, title, entries, can_go_up);
        }
    }

    pub(super) fn personalise_outcome(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Nothing | Outcome::Redraw => {}
            Outcome::Apply(wallpaper) => self.set_wallpaper(wallpaper),
            Outcome::Look(mode) => self.set_look(mode),
            Outcome::Browse => {
                let start = self.pictures_folder();
                self.browse_to(start);
            }
            Outcome::Open(folder) => self.browse_to(folder),
            Outcome::Up => {
                // A drive's root goes up to My Computer.
                let chooser = self.settings.as_ref().and_then(|w| w.personalise.as_ref()).and_then(|p| p.chooser.as_ref());
                if let Some(parent) = chooser.and_then(|c| self.volume.as_ref()?.parent(&c.folder)) {
                    self.browse_to(parent);
                }
            }
            Outcome::Choose(path) => {
                if let Some(page) = self.settings.as_mut().and_then(|w| w.personalise.as_mut()) {
                    page.chooser = None;
                }
                self.set_wallpaper_picture(&path);
            }
        }
    }
}
