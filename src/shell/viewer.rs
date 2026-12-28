//! The picture viewer (#616): a small window of the shell that shows a
//! PNG, BMP, JPEG or GIF, so a screenshot's notice and a double click in
//! the folder window open the picture rather than its folder.
//!
//! - **Opened for the kinds nothing else opens.** It is the default for
//!   .png, .bmp, .jpg, .jpeg, .jpe, .jfif and .gif only where the user's
//!   associations (the registry's classes, `WIN.INI [Extensions]`) name no
//!   program that is there: an installed IrfanView, or Paint for .bmp,
//!   keeps the kinds it registers ([`opens`]), unless the user chose the
//!   viewer in Default apps. A program's `ShellExecute` of such a picture
//!   opens it here too (#1031: `win32::explorer`'s `Picture` request).
//! - **Fit, never enlarged** (Windows' Photos and Photo Viewer): the
//!   picture as large as the window allows up to 100 %; Ctrl+plus,
//!   Ctrl+minus and Ctrl+wheel zoom (`zoom`), Ctrl+0 shows its pixels
//!   1:1, F fits it again. Zoomed past the window it scrolls with the
//!   arrows, the wheel or a drag.
//! - **The folder's pictures in turn:** Left and Right (PageUp and
//!   PageDown always, Home and End the first and last) go through the
//!   pictures of its folder in the folder window's order, round from the
//!   last to the first, as Photo Viewer does.
//! - **Copy** (Ctrl+C: CF_DIB and PNG, as a screenshot), **Edit** (E: the
//!   markup window), **Open the folder** (O: the folder window, the
//!   picture chosen), **Delete** (Delete: to the Recycle Bin, asked as
//!   the folder window asks). Its size in pixels and the file's in bytes
//!   are on the line under it.
//! - **Turned, copied, alone on the screen** (#2442): L and R turn what
//!   shows a quarter (the file is not changed), Ctrl+S saves it as shown
//!   as a new PNG beside it, F11 shows the picture alone on the whole
//!   screen (F11 or Escape goes back). An icon file shows its largest
//!   image. A file too large, damaged or no picture says so (`load`).
//! - **Keyboard-first and heard:** every button shows its key; Tab goes
//!   through them and back to the picture; a screen reader hears the
//!   picture, where it is in the folder, the zoom and the keys
//!   ([`Viewer::spoken`]). At the user's scale, as the markup window.
//!
//! The window is pure ([`Viewer`]); the shell reads the files and keeps
//! the clipboard (`impl Shell` below).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::cell::RefCell;

use super::panel::{self, Focus, Item, Role, Scale, TEXT};
use super::volume::{self, VolPath};
use super::zoom::{self, Zoom};
use super::{Key, Mods, PointerOutcome, Shell};
use crate::win32::cursor::Shape;
use crate::win32::gfx::{Rect, Rgb, Surface};
use crate::win32::theme;
use crate::win32::user::Painter;

// ── What it opens ────────────────────────────────────────────────────────

pub mod load;

/// The extensions it shows (upper case, as `volume::extension` gives).
/// (An icon file, #2442, from the folder window; `win32::assoc`'s
/// pictures, what a program's ShellExecute hands it and Default apps
/// lists, are the others.)
pub const KINDS: [&str; 8] = ["PNG", "BMP", "JPG", "JPEG", "JPE", "JFIF", "GIF", "ICO"];

/// Whether a file named `name` is a picture it shows.
pub fn is_picture(name: &str) -> bool {
    KINDS.contains(&volume::extension(name).as_str())
}

/// Whether the viewer opens a file named `name`: a picture, when the
/// user's associations name no program (that is there) for its kind.
pub fn opens(name: &str, registered: bool) -> bool {
    is_picture(name) && !registered
}

/// A picture from a file's bytes, by what they are (not by the name):
/// PNG, BMP, JPEG or GIF (its first frame). What is transparent shows
/// over white.
pub fn decode(data: &[u8]) -> Option<Surface> {
    if crate::win32::png::is_png(data) {
        let rgba = crate::win32::png::decode(data)?;
        let mut out = Surface::new(rgba.width as i32, rgba.height as i32, 32);
        for (to, p) in out.pixels.iter_mut().zip(&rgba.pixels) {
            let a = p[3] as u32;
            let over = |c: u8| (c as u32 * a + 255 * (255 - a) + 127) / 255;
            *to = over(p[0]) << 16 | over(p[1]) << 8 | over(p[2]);
        }
        return Some(out);
    }
    if data.starts_with(b"BM") && data.len() > 14 {
        return crate::win32::clipboard::dib_to_surface(&data[14..]);
    }
    if crate::win32::jpeg::is_jpeg(data) {
        return crate::win32::jpeg::decode(data);
    }
    let (mut frame, clear) = crate::win32::gif::first_frame(data)?;
    for (p, clear) in frame.pixels.iter_mut().zip(clear) {
        if clear {
            *p = 0xFFFFFF;
        }
    }
    Some(frame)
}

/// The pictures among a folder's entries (as `Volume::list` sorts them,
/// the folder window's order): their names and sizes.
pub fn pictures(entries: &[volume::Entry]) -> Vec<(String, u64)> {
    entries.iter().filter(|e| !e.is_dir && is_picture(&e.name)).map(|e| (e.name.clone(), e.size)).collect()
}

// ── The window ───────────────────────────────────────────────────────────

// Sizes at 100 %.
const CAPTION: i32 = 34;
const BAR: i32 = 44;
const BUTTON_H: i32 = 32;
const PAD: i32 = 8;
const GAP: i32 = 4;
/// What the arrows scroll a zoomed picture by.
const STEP: i32 = 48;

/// A part of the window the pointer and the keyboard use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Previous,
    Next,
    ZoomOut,
    /// The zoom, in words (not focused).
    ZoomLevel,
    ZoomIn,
    ActualSize,
    Fit,
    Copy,
    Edit,
    OpenFolder,
    Delete,
    /// Under the picture (#2442): a quarter turn, a copy of it as it
    /// shows, and the picture alone on the whole screen.
    RotateLeft,
    RotateRight,
    SaveCopy,
    FullScreen,
    Close,
}

impl Part {
    /// Its label and its key.
    fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Previous => ("Previous", "Left"),
            Self::Next => ("Next", "Right"),
            Self::ZoomOut => ("Zoom out", "Ctrl+minus"),
            Self::ZoomLevel => ("", ""),
            Self::ZoomIn => ("Zoom in", "Ctrl+plus"),
            Self::ActualSize => ("1:1", "Ctrl+0"),
            Self::Fit => ("Fit", "F"),
            Self::Copy => ("Copy", "Ctrl+C"),
            Self::Edit => ("Edit", "E"),
            Self::OpenFolder => ("Open folder", "O"),
            Self::Delete => ("Delete", "Del"),
            Self::RotateLeft => ("Rotate left", "L"),
            Self::RotateRight => ("Rotate right", "R"),
            Self::SaveCopy => ("Save a copy", "Ctrl+S"),
            Self::FullScreen => ("Full screen", "F11"),
            Self::Close => ("Close", "Escape"),
        }
    }
}

/// What a step of the viewer comes to, for the shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    /// Another picture of the folder is to show: read it.
    Load,
    Copy,
    Edit,
    OpenFolder,
    Delete,
    /// Save the picture as it shows (turned) as a new PNG beside it.
    SaveCopy,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drag {
    None,
    /// The caption, grabbed at this offset from the window's corner.
    Window((i32, i32)),
    /// The picture, scrolled from where the press was and the scroll then.
    Pan { from: (i32, i32), scroll: (i32, i32) },
}

/// The viewer's window.
#[derive(Debug)]
pub struct Viewer {
    /// The folder (a guest path, `C:\...\Screenshots`) and its pictures
    /// (names and sizes in bytes), the one shown at `index`.
    pub folder: String,
    pub files: Vec<(String, u64)>,
    pub index: usize,
    /// The picture (None: it could not be read).
    pub picture: Option<Surface>,
    /// Why there is none, when the shell said (#2442).
    pub problem: Option<load::Problem>,
    /// The quarter turns to the right it shows with (the file is as it
    /// was: "Save a copy" keeps the turned picture).
    pub turned: u8,
    /// On the whole screen (F11): the window's place to go back to.
    pub full: Option<Rect>,
    screen: (i32, i32),
    pub rect: Rect,
    pub zoom: Zoom,
    scroll: (i32, i32),
    pub focus: Focus<Part>,
    canvas_ring: bool,
    hot: Option<Part>,
    drag: Drag,
    /// What just happened, shown under the picture and said first.
    pub message: Option<String>,
    scale: Scale,
    /// The picture as fitted (shown smaller, each pixel an average of
    /// several: kept, not made at every frame).
    fitted: RefCell<Option<((i32, i32), Vec<Rgb>)>>,
}

impl Viewer {
    /// The window on the picture `files[index]` of `folder`, on a screen
    /// of `screen` with a taskbar `taskbar` tall. Its picture comes with
    /// [`Viewer::show`].
    pub fn new(folder: &str, files: Vec<(String, u64)>, index: usize, screen: (i32, i32), taskbar: i32, scale: Scale) -> Self {
        Self {
            folder: folder.into(),
            index: index.min(files.len().saturating_sub(1)),
            files,
            picture: None,
            problem: None,
            turned: 0,
            full: None,
            screen,
            rect: super::markup::window_rect(screen, taskbar, scale),
            zoom: Zoom::Fit,
            scroll: (0, 0),
            focus: Focus::default(),
            canvas_ring: false,
            hot: None,
            drag: Drag::None,
            message: None,
            scale,
            fitted: RefCell::new(None),
        }
    }

    /// The picture read for the file shown (None: it could not be).
    /// A new picture is fitted again.
    pub fn show(&mut self, picture: Option<Surface>) {
        self.picture = picture;
        self.problem = None;
        self.turned = 0;
        self.zoom = Zoom::Fit;
        self.scroll = (0, 0);
        *self.fitted.borrow_mut() = None;
    }

    /// The file shown has no picture to show, and why (#2442).
    pub fn show_problem(&mut self, problem: load::Problem) {
        self.show(None);
        self.problem = Some(problem);
    }

    /// Why the file is not shown, in words.
    fn problem_words(&self) -> String {
        self.problem.as_ref().map_or_else(|| "This picture cannot be shown: it is not a PNG, BMP, JPEG or GIF this viewer reads.".into(), load::Problem::words)
    }

    /// A quarter turn of what shows (the file stays as it is), fitted
    /// again.
    pub fn turn(&mut self, clockwise: bool) -> Outcome {
        let Some(picture) = &self.picture else { return Outcome::Nothing };
        self.picture = Some(load::rotated(picture, clockwise));
        self.turned = (self.turned + if clockwise { 1 } else { 3 }) % 4;
        self.zoom = Zoom::Fit;
        self.scroll = (0, 0);
        *self.fitted.borrow_mut() = None;
        self.message = Some(format!("Rotated {}. The file is unchanged: Save a copy keeps it turned.", if clockwise { "right" } else { "left" }));
        Outcome::Redraw
    }

    /// The picture alone on the whole screen, or back in its window.
    pub fn toggle_full(&mut self) -> Outcome {
        match self.full.take() {
            Some(rect) => self.rect = rect,
            None => {
                self.full = Some(self.rect);
                self.rect = Rect::sized(0, 0, self.screen.0, self.screen.1);
                self.focus = Focus::default();
                self.drag = Drag::None;
            }
        }
        self.hot = None;
        self.scroll = (0, 0);
        Outcome::Redraw
    }

    /// The file's name.
    pub fn name(&self) -> &str {
        self.files.get(self.index).map_or("", |(n, _)| n.as_str())
    }

    /// The file shown, as a guest path.
    pub fn path(&self) -> String {
        if self.folder.ends_with('\\') {
            format!("{}{}", self.folder, self.name())
        } else {
            format!("{}\\{}", self.folder, self.name())
        }
    }

    pub fn title(&self) -> String {
        format!("{} - Pictures", self.name())
    }

    pub fn scale(&self) -> Scale {
        self.scale
    }

    /// The file shown is gone (deleted): the next one shows, or none is
    /// left (false: close).
    pub fn file_gone(&mut self) -> bool {
        if self.index < self.files.len() {
            self.files.remove(self.index);
        }
        if self.files.is_empty() {
            return false;
        }
        self.index %= self.files.len();
        true
    }

    // ── Where things are ─────────────────────────────────────────────────

    /// A size of the window's own parts: none on the whole screen, where
    /// the picture is alone.
    fn chrome(&self, size: i32) -> i32 {
        if self.full.is_some() {
            0
        } else {
            self.scale.px(size)
        }
    }

    pub fn caption_rect(&self) -> Rect {
        Rect::new(self.rect.left, self.rect.top, self.rect.right, self.rect.top + self.chrome(CAPTION))
    }

    fn bar(&self) -> Rect {
        let top = self.caption_rect().bottom;
        Rect::new(self.rect.left, top, self.rect.right, top + self.chrome(BAR))
    }

    fn status_row(&self) -> Rect {
        Rect::new(self.rect.left, self.rect.bottom - self.chrome(BAR), self.rect.right, self.rect.bottom)
    }

    /// Where the picture is shown.
    pub fn canvas(&self) -> Rect {
        let pad = self.chrome(PAD);
        Rect::new(self.rect.left + pad, self.bar().bottom, self.rect.right - pad, self.status_row().top)
    }

    /// The room the picture has: the canvas less its margin.
    pub fn room(&self) -> Rect {
        self.canvas().inflate(-self.chrome(PAD), -self.chrome(PAD))
    }

    fn size(&self) -> (i32, i32) {
        self.picture.as_ref().map_or((1, 1), |p| (p.width, p.height))
    }

    /// Where the picture shows.
    pub fn view(&self) -> Rect {
        zoom::place(self.size(), self.room(), self.zoom, self.scroll)
    }

    /// How large it shows, in percent.
    pub fn percent(&self) -> i32 {
        zoom::percent(self.size().0, self.view().width())
    }

    /// Whether it is larger than the room (it scrolls), across and down.
    fn scrolls(&self) -> (bool, bool) {
        let (v, r) = (self.view(), self.room());
        (v.width() > r.width(), v.height() > r.height())
    }

    /// The labels' tier: 0 with the keys, 1 without.
    fn tier(&self) -> u8 {
        let s = self.scale;
        let room = self.rect.width() - 2 * s.px(PAD);
        let all: i32 = BUTTONS.iter().map(|p| button_width(*p, 0, s)).sum::<i32>() + level_width(s) + s.px(GAP) * (BUTTONS.len() as i32 + 3) + s.px(48);
        if all <= room {
            0
        } else {
            1
        }
    }

    /// The width of the buttons under the picture.
    fn under_width(&self) -> i32 {
        let (s, tier) = (self.scale, self.tier());
        UNDER.iter().map(|p| button_width(*p, tier, s) + s.px(GAP)).sum::<i32>() - s.px(GAP)
    }

    /// The parts, in reading order.
    pub fn items(&self) -> Vec<Item<Part>> {
        // On the whole screen the picture is alone: the keys do it all.
        if self.full.is_some() {
            return Vec::new();
        }
        let s = self.scale;
        let tier = self.tier();
        let (gap, h) = (s.px(GAP), s.px(BUTTON_H));
        let bar = self.bar();
        let top = bar.top + (bar.height() - h) / 2;
        let mut items = Vec::new();
        let some = self.picture.is_some();
        let many = self.files.len() > 1;
        let percent = self.percent();
        let level = format!("{percent} %");
        let mut x = self.rect.left + s.px(PAD);
        let add = |items: &mut Vec<Item<Part>>, x: &mut i32, part: Part, enabled: bool, state: String| {
            let w = if part == Part::ZoomLevel { level_width(s) } else { button_width(part, tier, s) };
            let (label, _) = part.label();
            let (role, name) = if part == Part::ZoomLevel { (Role::Text, level.clone()) } else { (if part == Part::Fit { Role::Toggle } else { Role::Button }, label.to_string()) };
            let name = if part == Part::ActualSize { "Actual size".to_string() } else { name };
            items.push(Item::new(part, Rect::sized(*x, top, w, h), role, name, state).disabled(!enabled));
            *x += w + gap;
        };
        let key = |part: Part| format!("shortcut {}", part.label().1);
        let picture = format!("picture {} of {}, ", self.index + 1, self.files.len().max(1));
        add(&mut items, &mut x, Part::Previous, many, format!("{picture}{}", key(Part::Previous)));
        add(&mut items, &mut x, Part::Next, many, format!("{picture}{}", key(Part::Next)));
        x += s.px(12);
        add(&mut items, &mut x, Part::ZoomOut, some && percent > zoom::STEPS[0], format!("{level}, {}", key(Part::ZoomOut)));
        add(&mut items, &mut x, Part::ZoomLevel, true, String::new());
        add(&mut items, &mut x, Part::ZoomIn, some && percent < zoom::STEPS[zoom::STEPS.len() - 1], format!("{level}, {}", key(Part::ZoomIn)));
        add(&mut items, &mut x, Part::ActualSize, some, key(Part::ActualSize));
        add(&mut items, &mut x, Part::Fit, some, format!("{}, {}", if self.zoom == Zoom::Fit { "On" } else { "Off" }, key(Part::Fit)));
        // Copy, Edit, the folder and Delete at the right.
        let right: Vec<Part> = vec![Part::Copy, Part::Edit, Part::OpenFolder, Part::Delete];
        let total: i32 = right.iter().map(|p| button_width(*p, tier, s) + gap).sum::<i32>() - gap;
        let mut x = (self.rect.right - s.px(PAD) - total).max(x + s.px(12));
        for part in right {
            let enabled = part == Part::OpenFolder || part == Part::Delete || some;
            add(&mut items, &mut x, part, enabled, key(part));
        }
        // Under the picture, at the right of its line (#2442): the turns,
        // the copy and the whole screen.
        let row = self.status_row();
        let top = row.top + (row.height() - h) / 2;
        let mut x = row.right - s.px(PAD) - self.under_width();
        for part in UNDER {
            let w = button_width(part, tier, s);
            let state = if part == Part::SaveCopy { format!("as a PNG file beside it, {}", key(part)) } else { key(part) };
            items.push(Item::new(part, Rect::sized(x, top, w, h), Role::Button, part.label().0, state).disabled(!some));
            x += w + gap;
        }
        let cap = self.caption_rect();
        let close = s.px(CAPTION - 8);
        items.push(Item::new(Part::Close, Rect::sized(cap.right - s.px(4) - close, cap.top + (cap.height() - close) / 2, close, close), Role::Button, "Close", key(Part::Close)));
        items
    }

    // ── Doing things ─────────────────────────────────────────────────────

    /// Show the picture `by` places on (back when negative), round the
    /// folder's ends.
    pub fn go(&mut self, by: i32) -> Outcome {
        let n = self.files.len() as i32;
        if n < 2 {
            self.message = Some("It is the only picture in its folder.".into());
            return Outcome::Redraw;
        }
        self.index = (self.index as i32 + by).rem_euclid(n) as usize;
        self.message = None;
        Outcome::Load
    }

    fn go_to(&mut self, index: usize) -> Outcome {
        if index == self.index || self.files.is_empty() {
            return Outcome::Nothing;
        }
        self.index = index.min(self.files.len() - 1);
        self.message = None;
        Outcome::Load
    }

    /// Zoom to `to`, about the screen's `at` (else the room's middle).
    pub fn set_zoom(&mut self, to: Zoom, at: Option<(i32, i32)>) -> Outcome {
        if self.picture.is_none() {
            return Outcome::Nothing;
        }
        let room = self.room();
        let at = at.unwrap_or((room.left + room.width() / 2, room.top + room.height() / 2));
        self.scroll = zoom::anchored(self.size(), room, self.view(), to, at);
        self.zoom = to;
        self.message = Some(format!("Zoom {} %.", self.percent()));
        Outcome::Redraw
    }

    fn zoom_step(&mut self, up: bool, at: Option<(i32, i32)>) -> Outcome {
        let to = zoom::step(self.percent(), up);
        self.set_zoom(Zoom::Percent(to), at)
    }

    /// Scroll by (`dx`, `dy`) of the view's pixels: whether it moved.
    fn scroll_by(&mut self, dx: i32, dy: i32) -> bool {
        let (v, r) = (self.view(), self.room());
        let clamp = |s| zoom::clamp_scroll((v.width(), v.height()), (r.width(), r.height()), s);
        let before = clamp(self.scroll);
        let after = clamp((before.0 + dx, before.1 + dy));
        self.scroll = after;
        after != before
    }

    fn activate(&mut self, part: Part) -> Outcome {
        match part {
            Part::Previous => self.go(-1),
            Part::Next => self.go(1),
            Part::ZoomOut => self.zoom_step(false, None),
            Part::ZoomIn => self.zoom_step(true, None),
            Part::ActualSize => self.set_zoom(Zoom::Percent(100), None),
            Part::Fit => self.set_zoom(Zoom::Fit, None),
            Part::ZoomLevel => Outcome::Nothing,
            Part::Copy if self.picture.is_some() => {
                self.message = Some("Copied to the clipboard.".into());
                Outcome::Copy
            }
            Part::Edit if self.picture.is_some() => Outcome::Edit,
            Part::Copy | Part::Edit => Outcome::Nothing,
            Part::OpenFolder => Outcome::OpenFolder,
            Part::Delete => Outcome::Delete,
            Part::RotateLeft => self.turn(false),
            Part::RotateRight => self.turn(true),
            Part::SaveCopy if self.picture.is_some() => Outcome::SaveCopy,
            Part::SaveCopy => Outcome::Nothing,
            Part::FullScreen => self.toggle_full(),
            Part::Close => Outcome::Close,
        }
    }

    // ── The pointer ──────────────────────────────────────────────────────

    pub fn cursor(&self, x: i32, y: i32) -> Shape {
        match self.drag {
            Drag::Pan { .. } => return Shape::SizeAll,
            Drag::Window(_) => return Shape::Arrow,
            Drag::None => {}
        }
        let (across, down) = self.scrolls();
        if (across || down) && self.canvas().contains(x, y) && panel::hit(&self.items(), x, y).is_none() {
            return Shape::SizeAll;
        }
        Shape::Arrow
    }

    pub fn pointer_move(&mut self, x: i32, y: i32) -> Outcome {
        let hot = if matches!(self.drag, Drag::None) { panel::hit(&self.items(), x, y) } else { None };
        let changed = core::mem::replace(&mut self.hot, hot) != hot;
        match self.drag {
            Drag::None => {
                if changed {
                    Outcome::Redraw
                } else {
                    Outcome::Nothing
                }
            }
            Drag::Window((gx, gy)) => {
                let (w, h) = (self.rect.width(), self.rect.height());
                self.rect = Rect::sized(x - gx, (y - gy).max(0), w, h);
                Outcome::Redraw
            }
            Drag::Pan { from, scroll } => {
                self.scroll = scroll;
                self.scroll_by(from.0 - x, from.1 - y);
                Outcome::Redraw
            }
        }
    }

    /// The left button down at (x, y) (the right one does nothing).
    pub fn pointer_down(&mut self, x: i32, y: i32, left: bool) -> Outcome {
        if !left {
            return Outcome::Nothing;
        }
        self.focus.ring = false;
        self.canvas_ring = false;
        let items = self.items();
        if let Some(part) = panel::hit(&items, x, y) {
            self.hot = Some(part);
            if items.iter().any(|i| i.id == part && !i.enabled) {
                return Outcome::Nothing;
            }
            self.focus.id = None;
            return self.activate(part);
        }
        if self.caption_rect().contains(x, y) {
            self.drag = Drag::Window((x - self.rect.left, y - self.rect.top));
            return Outcome::Nothing;
        }
        self.focus.id = None;
        let (across, down) = self.scrolls();
        if (across || down) && self.canvas().contains(x, y) {
            let (v, r) = (self.view(), self.room());
            let scroll = zoom::clamp_scroll((v.width(), v.height()), (r.width(), r.height()), self.scroll);
            self.drag = Drag::Pan { from: (x, y), scroll };
        }
        Outcome::Redraw
    }

    pub fn pointer_up(&mut self, x: i32, y: i32) -> Outcome {
        let outcome = self.pointer_move(x, y);
        self.drag = Drag::None;
        outcome
    }

    /// Whether a drag goes on (the pointer is the window's until it ends).
    pub fn dragging(&self) -> bool {
        !matches!(self.drag, Drag::None)
    }

    /// Whether it is the window itself that goes with the pointer.
    pub(super) fn moving_window(&self) -> bool {
        matches!(self.drag, Drag::Window(_))
    }

    /// The wheel over the window: Ctrl zooms at the pointer; else it
    /// scrolls a picture larger than the window, or (when it fits) goes
    /// to the previous picture (away from the user) or the next.
    pub fn wheel(&mut self, x: i32, y: i32, lines: i32, mods: Mods) -> Outcome {
        if lines == 0 {
            return Outcome::Nothing;
        }
        if mods.ctrl {
            let at = self.room().contains(x, y).then_some((x, y));
            return self.zoom_step(lines > 0, at);
        }
        let (across, down) = self.scrolls();
        let step = -lines * self.scale.px(STEP);
        if mods.shift && across || !mods.shift && down {
            let moved = if mods.shift { self.scroll_by(step, 0) } else { self.scroll_by(0, step) };
            return if moved { Outcome::Redraw } else { Outcome::Nothing };
        }
        self.go(if lines > 0 { -1 } else { 1 })
    }

    // ── The keyboard ─────────────────────────────────────────────────────

    pub fn key(&mut self, key: Key, mods: Mods) -> Outcome {
        let letter = match key {
            Key::Char(c) => Some(c.to_ascii_lowercase()),
            _ => None,
        };
        // F11: the whole screen and back; Escape there is back too.
        if key == Key::F11 || (key == Key::Escape && self.full.is_some()) {
            return self.toggle_full();
        }
        if mods.ctrl && !mods.alt {
            match letter {
                Some('=' | '+') => return self.zoom_step(true, None),
                Some('-' | '_') => return self.zoom_step(false, None),
                Some('0') => return self.set_zoom(Zoom::Percent(100), None),
                Some('c') => return self.activate(Part::Copy),
                Some('s') => return self.activate(Part::SaveCopy),
                Some('w') => return Outcome::Close,
                _ => {}
            }
        }
        let items = self.items();
        if key == Key::Tab && items.is_empty() {
            return Outcome::Nothing;
        }
        if key == Key::Tab {
            // Through the parts, and from the last back to the picture.
            let current = self.focus.index(&items);
            let next = panel::tab(&items, current, mods.shift);
            let wrapped = match (current, next) {
                (Some(c), Some(n)) => {
                    if mods.shift {
                        n > c
                    } else {
                        n < c
                    }
                }
                _ => false,
            };
            self.focus = if wrapped { Focus::default() } else { Focus { id: next.map(|n| items[n].id), ring: true } };
            self.canvas_ring = self.focus.id.is_none();
            return Outcome::Redraw;
        }
        if let Some(part) = self.focus.id {
            match key {
                Key::Enter | Key::Char(' ') => {
                    self.focus.ring = true;
                    if items.iter().any(|i| i.id == part && !i.enabled) {
                        return Outcome::Nothing;
                    }
                    return self.activate(part);
                }
                Key::Escape => {
                    self.focus = Focus::default();
                    self.canvas_ring = true;
                    return Outcome::Redraw;
                }
                Key::Left | Key::Right | Key::Up | Key::Down | Key::Home | Key::End => {
                    let stops: Vec<usize> = (0..items.len()).filter(|&i| items[i].stops()).collect();
                    let at = self.focus.index(&items).and_then(|i| stops.iter().position(|&s| s == i)).unwrap_or(0);
                    let to = match key {
                        Key::Left | Key::Up => at.checked_sub(1).unwrap_or(stops.len() - 1),
                        Key::Right | Key::Down => (at + 1) % stops.len(),
                        Key::Home => 0,
                        _ => stops.len() - 1,
                    };
                    self.focus = Focus { id: Some(items[stops[to]].id), ring: true };
                    return Outcome::Redraw;
                }
                _ => {}
            }
        }
        if !mods.ctrl && !mods.alt {
            match letter {
                Some('+' | '=') => return self.zoom_step(true, None),
                Some('-') => return self.zoom_step(false, None),
                Some('f') => return self.set_zoom(Zoom::Fit, None),
                Some('e') => return self.activate(Part::Edit),
                Some('o') => return self.activate(Part::OpenFolder),
                Some('l') => return self.turn(false),
                Some('r') => return self.turn(true),
                _ => {}
            }
        }
        self.canvas_ring = true;
        let step = self.scale.px(STEP);
        let (across, down) = self.scrolls();
        match key {
            Key::Escape => Outcome::Close,
            Key::Delete => Outcome::Delete,
            Key::PageUp | Key::Backspace => self.go(-1),
            Key::PageDown | Key::Char(' ') => self.go(1),
            Key::Home => self.go_to(0),
            Key::End => self.go_to(self.files.len().saturating_sub(1)),
            // Zoomed past the window the arrows scroll it (Photo
            // Viewer); else Left and Right go through the folder.
            Key::Left if across => self.scrolled(-step, 0),
            Key::Right if across => self.scrolled(step, 0),
            Key::Up if down => self.scrolled(0, -step),
            Key::Down if down => self.scrolled(0, step),
            Key::Left => self.go(-1),
            Key::Right => self.go(1),
            _ => Outcome::Nothing,
        }
    }

    fn scrolled(&mut self, dx: i32, dy: i32) -> Outcome {
        if self.scroll_by(dx, dy) {
            Outcome::Redraw
        } else {
            Outcome::Nothing
        }
    }

    // ── Words ────────────────────────────────────────────────────────────

    /// The line under the picture: its size, the file's, where it is in
    /// the folder and the zoom.
    pub fn status(&self) -> String {
        let bytes = self.files.get(self.index).map_or(0, |(_, b)| *b);
        let place = format!("{} of {}", self.index + 1, self.files.len().max(1));
        match &self.picture {
            Some(p) if self.turned != 0 => format!("{} \u{d7} {} pixels  \u{b7}  {}  \u{b7}  {place}  \u{b7}  {} %  \u{b7}  rotated {}\u{b0}", p.width, p.height, super::recycle::size_text(bytes), self.percent(), 90 * self.turned as u32),
            Some(p) => format!("{} \u{d7} {} pixels  \u{b7}  {}  \u{b7}  {place}  \u{b7}  {} %", p.width, p.height, super::recycle::size_text(bytes), self.percent()),
            None => format!("{}  \u{b7}  {place}", super::recycle::size_text(bytes)),
        }
    }

    /// What a screen reader says now: the part with the keyboard, else
    /// the picture, where it is, the zoom and the keys.
    pub fn spoken(&self) -> String {
        let items = self.items();
        if let Some(item) = self.focus.item(&items) {
            return panel::describe(item);
        }
        let mut words = String::new();
        if let Some(message) = &self.message {
            words.push_str(message);
            words.push(' ');
        }
        let bytes = super::recycle::size_text(self.files.get(self.index).map_or(0, |(_, b)| *b));
        let place = format!("picture {} of {} in its folder", self.index + 1, self.files.len().max(1));
        match &self.picture {
            Some(p) => {
                let zoom = if self.zoom == Zoom::Fit { format!("fitted, {} %", self.percent()) } else { format!("zoom {} %", self.percent()) };
                words.push_str(&format!("Pictures, {}, {} by {} pixels, {bytes}, {place}, {zoom}. ", self.name(), p.width, p.height));
            }
            None if self.problem.is_some() => words.push_str(&format!("Pictures, {}, {bytes}, {place}. {} ", self.name(), self.problem_words())),
            None => words.push_str(&format!("Pictures, {}, {bytes}, {place}. It cannot be shown: it is not a PNG, BMP, JPEG or GIF picture this viewer reads. ", self.name())),
        }
        if self.full.is_some() {
            words.push_str("On the whole screen: F11 or Escape goes back to the window. ");
        }
        let (across, down) = self.scrolls();
        if across || down {
            words.push_str("The arrow keys scroll it, Page Up and Page Down go to the previous and next picture. ");
        } else {
            words.push_str("Left and Right go to the previous and next picture. ");
        }
        words.push_str("Control plus and minus zoom, Control 0 shows it at its size, F fits it. Control C copies it, E edits it, O opens its folder, Delete deletes it. L and R rotate it, Control S saves a copy, F11 shows it on the whole screen. Tab for the toolbar, Escape closes.");
        words
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub fn paint(&self, p: &mut Painter<'_>, active: bool) {
        let s = self.scale;
        let r = self.rect;
        // On the whole screen: the picture alone, on black.
        if self.full.is_some() {
            p.fill(r, 0x000000);
            let clip = p.clip.clone();
            p.clip = clip.intersect_rect(&p.device(r));
            self.paint_picture(p);
            p.clip = clip;
            return;
        }
        theme::rounded_box(p, r, s.px(8), theme::surface(), if active { theme::accent() } else { theme::border() });
        let items = self.items();
        let cap = self.caption_rect();
        let close_left = items.iter().find(|i| i.id == Part::Close).map_or(cap.right, |i| i.rect.left);
        let title = panel::fit(&self.title(), close_left - cap.left - s.px(20), true, TEXT, s);
        panel::text_in(p, cap, cap.left + s.px(12), &title, if active { theme::text() } else { theme::text_secondary() }, true, s);
        let canvas = self.canvas();
        p.fill(canvas, theme::well());
        let clip = p.clip.clone();
        p.clip = clip.intersect_rect(&p.device(canvas));
        self.paint_picture(p);
        p.clip = clip;
        for item in &items {
            self.paint_item(p, item);
        }
        let row = self.status_row();
        let line = self.message.clone().unwrap_or_else(|| self.status());
        // (Up to the buttons at its right.)
        let room = row.width() - s.px(PAD * 4) - self.under_width();
        panel::text_in(p, row, row.left + s.px(PAD + 4), &panel::fit(&line, room, false, TEXT, s), if self.message.is_some() { theme::text() } else { theme::text_secondary() }, false, s);
        if let Some(item) = self.focus.ring.then(|| self.focus.item(&items)).flatten() {
            panel::ring(p, item.rect, s);
        } else if self.canvas_ring && self.focus.id.is_none() && active {
            panel::ring(p, canvas.inflate(-s.px(3) - 1, -s.px(3) - 1), s);
        }
    }

    fn paint_picture(&self, p: &mut Painter<'_>) {
        let s = self.scale;
        let Some(picture) = &self.picture else {
            // Why not, in as many lines as it takes, in the middle.
            let c = self.canvas();
            let lines = panel::wrap(&self.problem_words(), c.width() - s.px(32), TEXT, s);
            let pitch = s.px(20);
            let mut top = c.top + (c.height() - pitch * lines.len() as i32) / 2;
            for line in lines {
                let w = panel::width(&line, false, TEXT, s);
                panel::text_in(p, Rect::sized(c.left, top, c.width(), pitch), c.left + (c.width() - w) / 2, &line, theme::text_secondary(), false, s);
                top += pitch;
            }
            return;
        };
        let view = self.view();
        let (vw, vh) = (view.width(), view.height());
        let shown = view.intersect(&self.canvas());
        // Shown smaller: made once and kept (each pixel averages several).
        if vw <= picture.width && vh <= picture.height {
            let mut fitted = self.fitted.borrow_mut();
            if fitted.as_ref().is_none_or(|(size, _)| *size != (vw, vh)) {
                let mut pixels = Vec::with_capacity((vw * vh) as usize);
                for y in 0..vh {
                    for x in 0..vw {
                        pixels.push(zoom::sample(picture, (vw, vh), x, y));
                    }
                }
                *fitted = Some(((vw, vh), pixels));
            }
            let (_, pixels) = fitted.as_ref().expect("made");
            for sy in shown.top..shown.bottom {
                for sx in shown.left..shown.right {
                    p.pixel(sx, sy, pixels[((sy - view.top) * vw + sx - view.left) as usize]);
                }
            }
        } else {
            for sy in shown.top..shown.bottom {
                for sx in shown.left..shown.right {
                    p.pixel(sx, sy, zoom::sample(picture, (vw, vh), sx - view.left, sy - view.top));
                }
            }
        }
        p.outline(view.inflate(1, 1), theme::border());
    }

    fn paint_item(&self, p: &mut Painter<'_>, item: &Item<Part>) {
        let s = self.scale;
        let hot = self.hot == Some(item.id) && item.enabled;
        match item.id {
            Part::Close => super::banner::paint_close(p, item.rect, hot, s),
            Part::ZoomLevel => panel::text_in(p, item.rect, item.rect.left + s.px(4), &item.name, theme::text(), false, s),
            part => {
                let on = part == Part::Fit && self.zoom == Zoom::Fit;
                panel::face(p, item.rect, on, hot, s);
                let colour = if !item.enabled { theme::text_disabled() } else if on { theme::on_accent() } else { theme::text() };
                let (label, key) = part.label();
                let x = item.rect.left + s.px(10);
                panel::text_in(p, item.rect, x, label, colour, false, s);
                if self.tier() == 0 {
                    let x = x + panel::width(label, false, TEXT, s) + s.px(8);
                    panel::text_in(p, item.rect, x, key, if on { 0xD8E4FF } else { theme::text_secondary() }, false, s);
                }
            }
        }
    }
}

/// The toolbar's buttons, for the tier.
const BUTTONS: [Part; 10] = [Part::Previous, Part::Next, Part::ZoomOut, Part::ZoomIn, Part::ActualSize, Part::Fit, Part::Copy, Part::Edit, Part::OpenFolder, Part::Delete];

/// The buttons under the picture, at the right of its line (#2442).
const UNDER: [Part; 4] = [Part::RotateLeft, Part::RotateRight, Part::SaveCopy, Part::FullScreen];

/// A button's width with its key (tier 0) or without (1).
fn button_width(part: Part, tier: u8, s: Scale) -> i32 {
    let (label, key) = part.label();
    match tier {
        0 => panel::width(label, false, TEXT, s) + s.px(8) + panel::width(key, false, TEXT, s) + s.px(20),
        _ => panel::width(label, false, TEXT, s) + s.px(20),
    }
}

fn level_width(s: Scale) -> i32 {
    panel::width("1600 %", false, TEXT, s) + s.px(8)
}

// ── The shell's side ─────────────────────────────────────────────────────

/// The viewer's state in the shell.
#[derive(Debug, Default)]
pub struct State {
    pub window: Option<Box<Viewer>>,
    /// It has the keyboard.
    pub focus: bool,
    /// It is in front of the markup window (both are on top of the rest).
    pub over_markup: bool,
}

impl Shell {
    /// Whether the viewer opens the file at `path` (a picture nothing
    /// else is registered for).
    pub(super) fn viewer_opens(&self, path: &[String]) -> bool {
        let Some(volume) = &self.volume else { return false };
        let name = path.last().map_or("", String::as_str);
        if !is_picture(name) {
            return false;
        }
        // The user chose it in Default apps (#1031): over any program.
        let ext = format!(".{}", volume::extension(name).to_ascii_lowercase());
        if crate::win32::assoc::viewer_chosen(&ext, &self.user_hkcu()) {
            return true;
        }
        let registered = self.association(path).is_some() || super::setup::association(volume, &volume::extension(name)).is_some();
        opens(name, registered)
    }

    /// Open the picture at `path` in the viewer, with its folder's
    /// pictures to go through: in front, with the keyboard.
    pub(super) fn open_picture(&mut self, path: VolPath) {
        let Some(volume) = self.volume.clone() else { return };
        if self.secure_shown() {
            return;
        }
        let Some((name, parent)) = path.split_last() else { return };
        let mut files = volume.list(parent).map(|entries| pictures(&entries)).unwrap_or_default();
        let index = match files.iter().position(|(n, _)| n.eq_ignore_ascii_case(name)) {
            Some(i) => i,
            None => {
                files.insert(0, (name.clone(), volume.entry(&path).map_or(0, |e| e.size)));
                0
            }
        };
        let folder = volume.guest_path(parent);
        let rect = self.viewer.window.as_ref().map(|w| w.full.unwrap_or(w.rect));
        let mut viewer = Viewer::new(&folder, files, index, self.screen, crate::win32::user::taskbar_height(), self.panel_scale());
        // Another picture opened goes in the same place.
        if let Some(rect) = rect {
            viewer.rect = rect;
        }
        self.menu = None;
        self.commit_rename();
        self.taskmgr_focus = false;
        self.screenshots.markup_focus = false;
        self.viewer.window = Some(Box::new(viewer));
        self.viewer.focus = true;
        self.viewer.over_markup = true;
        self.viewer_load();
    }

    /// Read the picture the viewer is on.
    fn viewer_load(&mut self) {
        let Some(volume) = self.volume.clone() else { return };
        let Some(viewer) = self.viewer.window.as_mut() else { return };
        let path = volume::from_guest(&viewer.path());
        // (A file too large is not read at all, #2442.)
        let size = viewer.files.get(viewer.index).map_or(0, |(_, bytes)| *bytes);
        let picture = if size > load::MAX_FILE { Err(load::Problem::FileTooLarge(size)) } else { volume.read(&path).map_err(|_| load::Problem::Unreadable).and_then(|bytes| load::load(&bytes)) };
        match picture {
            Ok(picture) => viewer.show(Some(picture)),
            Err(problem) => viewer.show_problem(problem),
        }
    }

    /// "Save a copy" (#2442): the picture as it shows (turned) as a new
    /// PNG file beside its file, "<name> (copy).png", none written over.
    /// The line under the picture says what it is called, or why not.
    fn viewer_save_copy(&mut self) {
        let Some(volume) = self.volume.clone() else { return };
        let Some(viewer) = self.viewer.window.as_ref() else { return };
        let Some(picture) = viewer.picture.clone() else { return };
        let path = volume::from_guest(&viewer.path());
        let Some((name, parent)) = path.split_last() else { return };
        let stem = name.rsplit_once('.').map_or(name.as_str(), |(stem, _)| stem);
        let copy = volume.unique_name(parent, &format!("{stem} (copy)"), "png");
        let target = volume::join(parent, &copy);
        let said = if !volume.writable() {
            "The copy could not be saved: the disk is write-protected.".to_string()
        } else if crate::win32::security::access::file(&self.acting_token(), crate::win32::security::FileOp::Write, &volume.guest_path(&target), &|_| false) == crate::win32::security::Decision::Deny {
            "The copy could not be saved: you do not have permission to save in this folder.".to_string()
        } else {
            match volume.write(&target, &super::capture::png_file(&picture)) {
                Ok(()) => format!("Saved a copy as {copy}."),
                Err(why) => format!("The copy could not be saved: {why}"),
            }
        };
        self.refresh();
        if let Some(viewer) = self.viewer.window.as_mut() {
            viewer.message = Some(said);
        }
    }

    pub fn viewer(&self) -> Option<&Viewer> {
        self.viewer.window.as_deref()
    }

    pub fn viewer_focused(&self) -> bool {
        self.viewer.focus && self.viewer.window.is_some()
    }

    pub fn close_viewer(&mut self) {
        let open = self.viewer.window.take().is_some();
        let had_keyboard = core::mem::take(&mut self.viewer.focus) && open;
        self.shell_window_closed(had_keyboard);
    }

    /// The file the viewer shows was deleted (or moved): it goes on to
    /// the next one, or closes when none is left.
    pub(super) fn viewer_sync(&mut self) {
        let Some(volume) = self.volume.clone() else { return };
        let Some(viewer) = self.viewer.window.as_mut() else { return };
        if volume.exists(&volume::from_guest(&viewer.path())) {
            return;
        }
        if viewer.file_gone() {
            self.viewer_load();
        } else {
            self.close_viewer();
        }
    }

    /// What a step of the viewer came to: whether to redraw.
    fn viewer_outcome(&mut self, outcome: Outcome) -> bool {
        let Some(viewer) = self.viewer.window.as_ref() else { return false };
        let guest = viewer.path();
        match outcome {
            Outcome::Nothing => return false,
            Outcome::Redraw => {}
            Outcome::Load => self.viewer_load(),
            Outcome::Copy => {
                if let Some(picture) = viewer.picture.clone() {
                    super::capture::copy_picture(&self.clip_system(), &picture, &super::capture::png_file(&picture));
                }
            }
            Outcome::Edit => self.open_markup(&guest),
            Outcome::OpenFolder => {
                let request = crate::win32::explorer::Request::Folder { path: viewer.folder.clone(), select: vec![viewer.name().to_string()] };
                self.viewer.focus = false;
                self.show_requested(request);
            }
            Outcome::Delete => {
                let path = volume::from_guest(&guest);
                self.ask_delete_file(path, false);
            }
            Outcome::SaveCopy => self.viewer_save_copy(),
            Outcome::Close => self.close_viewer(),
        }
        true
    }

    /// A press: the viewer's when it is over it; elsewhere it no longer
    /// has the keyboard.
    pub(super) fn viewer_down(&mut self, x: i32, y: i32, left: bool) -> Option<PointerOutcome> {
        if !self.viewer.window.as_ref()?.rect.contains(x, y) {
            self.viewer.focus = false;
            return None;
        }
        self.viewer.focus = true;
        self.viewer.over_markup = true;
        self.screenshots.markup_focus = false;
        self.taskmgr_focus = false;
        self.commit_rename();
        let outcome = self.viewer.window.as_mut()?.pointer_down(x, y, left);
        self.viewer_outcome(outcome);
        Some(PointerOutcome::Handled)
    }

    /// The pointer let go while the viewer has it (a drag).
    pub(super) fn viewer_up(&mut self, x: i32, y: i32) -> Option<PointerOutcome> {
        let viewer = self.viewer.window.as_mut().filter(|v| v.dragging())?;
        let outcome = viewer.pointer_up(x, y);
        self.viewer_outcome(outcome);
        Some(PointerOutcome::Handled)
    }

    /// Motion: the viewer's while it drags, or over it.
    pub(super) fn viewer_move(&mut self, x: i32, y: i32, over_free: bool) -> Option<bool> {
        let viewer = self.viewer.window.as_mut()?;
        if !viewer.dragging() && !(over_free && viewer.rect.contains(x, y)) {
            return None;
        }
        let outcome = viewer.pointer_move(x, y);
        self.window_moved = viewer.moving_window();
        Some(self.viewer_outcome(outcome))
    }

    pub(super) fn viewer_cursor(&self, x: i32, y: i32) -> Option<Shape> {
        let viewer = self.viewer.window.as_ref()?;
        (viewer.dragging() || viewer.rect.contains(x, y)).then(|| viewer.cursor(x, y))
    }

    /// The wheel over the viewer (or the markup window, its zoom), with
    /// the modifiers held.
    pub(super) fn top_window_wheel(&mut self, x: i32, y: i32, lines: i32) -> Option<bool> {
        let mods = self.mods;
        let over_viewer = self.viewer.window.as_ref().is_some_and(|v| v.rect.contains(x, y));
        let over_markup = self.screenshots.markup.as_ref().is_some_and(|e| e.rect.contains(x, y));
        if over_viewer && (self.viewer.over_markup || !over_markup) {
            let outcome = self.viewer.window.as_mut()?.wheel(x, y, lines, mods);
            return Some(self.viewer_outcome(outcome));
        }
        if over_markup {
            return Some(self.markup_wheel(x, y, lines, mods));
        }
        None
    }

    /// Whether a window of the shell's that is on top of the programs'
    /// (the viewer, the markup window, Task Manager; Get started while it
    /// is in use) is at (x, y): the wheel there is the shell's.
    pub fn top_window_at(&self, x: i32, y: i32) -> bool {
        self.viewer.window.as_ref().is_some_and(|v| v.rect.contains(x, y))
            || self.screenshots.markup.as_ref().is_some_and(|e| e.rect.contains(x, y))
            || self.taskmgr.as_ref().is_some_and(|w| w.rect.contains(x, y))
            || self.shell_window_at(x, y, true) == Some(super::ShellWindow::GetStarted)
            || self.grid.as_ref().is_some_and(|g| g.layout.rect.contains(x, y))
    }

    /// A key while the viewer has the keyboard.
    pub(super) fn viewer_key(&mut self, key: Key, mods: Mods) -> bool {
        let Some(viewer) = self.viewer.window.as_mut() else { return false };
        let outcome = viewer.key(key, mods);
        self.viewer_outcome(outcome);
        true
    }

    pub(super) fn paint_viewer(&self, p: &mut Painter<'_>) {
        if let Some(viewer) = &self.viewer.window {
            viewer.paint(p, self.viewer_focused());
        }
    }

    /// What a screen reader says of the viewer.
    pub fn viewer_spoken(&self) -> Option<String> {
        self.viewer().map(Viewer::spoken)
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn plain(w: i32, h: i32, colour: Rgb) -> Surface {
        let mut s = Surface::new(w, h, 32);
        s.pixels.fill(colour);
        s
    }

    fn files(n: usize) -> Vec<(String, u64)> {
        (1..=n).map(|i| (format!("Screenshot {i}.png"), 1000 * i as u64)).collect()
    }

    /// A viewer over a 400 x 300 picture, the second of three, on a
    /// 1024 x 768 screen.
    fn viewer(picture: Surface) -> Viewer {
        let mut v = Viewer::new("C:\\My Documents\\Screenshots", files(3), 1, (1024, 768), 28, Scale::NORMAL);
        v.show(Some(picture));
        v
    }

    fn none() -> Mods {
        Mods::default()
    }

    fn ctrl() -> Mods {
        Mods { ctrl: true, ..Mods::default() }
    }

    fn item(v: &Viewer, part: Part) -> Item<Part> {
        v.items().into_iter().find(|i| i.id == part).unwrap_or_else(|| panic!("{part:?} is there"))
    }

    fn click(v: &mut Viewer, part: Part) -> Outcome {
        let r = item(v, part).rect;
        let (x, y) = (r.left + r.width() / 2, r.top + r.height() / 2);
        let o = v.pointer_down(x, y, true);
        v.pointer_up(x, y);
        o
    }

    #[test]
    fn it_opens_pictures_by_their_kind_only_where_nothing_else_is_registered() {
        for name in ["a.png", "B.PNG", "c.bmp", "d.jpg", "e.jpeg", "f.JPE", "g.jfif", "h.gif", "i.ico", "J.ICO"] {
            assert!(is_picture(name) && opens(name, false), "{name}");
            // An installed IrfanView (or Paint for .bmp) keeps them.
            assert!(!opens(name, true), "{name}");
        }
        for name in ["a.txt", "png", "a.png.exe", "a.tif", "a.webp"] {
            assert!(!opens(name, false), "{name}");
        }
        // The kinds a program's ShellExecute hands it (#1031) are these,
        // but an icon file (#2442: from the folder window).
        let mut kinds: Vec<String> = KINDS.iter().filter(|k| **k != "ICO").map(|k| format!(".{}", k.to_ascii_lowercase())).collect();
        kinds.sort();
        assert_eq!(kinds, crate::win32::assoc::PICTURE_EXTENSIONS);
    }

    #[test]
    fn it_reads_png_bmp_jpeg_and_gif_by_their_bytes() {
        let mut picture = plain(3, 2, 0x123456);
        picture.pixels[0] = 0xFF0000;
        let png = super::super::capture::png_file(&picture);
        assert_eq!(decode(&png).map(|p| p.pixels), Some(picture.pixels.clone()));
        let bmp = super::super::capture::bmp_file(&picture);
        let read = decode(&bmp).expect("a bitmap");
        assert_eq!((read.width, read.height, read.pixels[0]), (3, 2, 0xFF0000));
        // A JPEG named .png is still read: by its bytes.
        assert!(decode(b"not a picture at all").is_none());
        // A GIF: 2 x 1, its second pixel transparent: over white.
        let gif: &[u8] = &[
            b'G', b'I', b'F', b'8', b'9', b'a', 2, 0, 1, 0, 0x80, 0, 0, // screen, a 2-colour table
            0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, // red, blue
            0x21, 0xF9, 4, 1, 0, 0, 1, 0, // transparent: index 1
            0x2C, 0, 0, 0, 0, 2, 0, 1, 0, 0, // the image
            2, 2, 0x44, 0x0A, 0, // LZW: clear, 0, 1, end
            0x3B,
        ];
        let read = decode(gif).expect("a GIF");
        assert_eq!(read.pixels, vec![0xFF0000, 0xFFFFFF]);
    }

    #[test]
    fn a_folders_pictures_are_its_picture_files_in_the_folder_windows_order() {
        let entry = |name: &str, is_dir: bool, size: u64| volume::Entry { name: name.into(), is_dir, size };
        let entries = [entry("Holiday.png", true, 0), entry("a.txt", false, 5), entry("Shot 2.png", false, 20), entry("Shot 10.JPG", false, 30), entry("x.gif", false, 40)];
        assert_eq!(pictures(&entries), vec![("Shot 2.png".to_string(), 20), ("Shot 10.JPG".to_string(), 30), ("x.gif".to_string(), 40)]);
    }

    #[test]
    fn left_and_right_go_through_the_folder_round_its_ends_page_keys_always() {
        let mut v = viewer(plain(400, 300, 0));
        assert_eq!(v.key(Key::Right, none()), Outcome::Load);
        assert_eq!(v.index, 2);
        assert_eq!(v.key(Key::Right, none()), Outcome::Load);
        assert_eq!(v.index, 0, "round to the first");
        assert_eq!(v.key(Key::Left, none()), Outcome::Load);
        assert_eq!(v.index, 2, "round to the last");
        v.key(Key::PageUp, none());
        assert_eq!(v.index, 1);
        v.key(Key::Home, none());
        assert_eq!(v.index, 0);
        assert_eq!(v.key(Key::Home, none()), Outcome::Nothing);
        v.key(Key::End, none());
        assert_eq!((v.index, v.name(), v.path().as_str()), (2, "Screenshot 3.png", "C:\\My Documents\\Screenshots\\Screenshot 3.png"));
        // The buttons too.
        assert_eq!(click(&mut v, Part::Next), Outcome::Load);
        assert_eq!(v.index, 0);
        // Alone in its folder: nothing to go to, and it says so.
        let mut v = Viewer::new("C:\\", files(1), 0, (1024, 768), 28, Scale::NORMAL);
        v.show(Some(plain(10, 10, 0)));
        assert_eq!(v.key(Key::Right, none()), Outcome::Redraw);
        assert_eq!(v.message.as_deref(), Some("It is the only picture in its folder."));
        assert!(!item(&v, Part::Next).enabled);
        assert_eq!(v.path(), "C:\\Screenshot 1.png");
    }

    #[test]
    fn a_picture_is_fitted_never_enlarged_and_zooms_with_the_keys_and_buttons() {
        // Small: 100 %, not enlarged.
        let v = viewer(plain(400, 300, 0));
        assert_eq!((v.view().width(), v.percent()), (400, 100));
        // Large: fitted.
        let mut v = viewer(plain(4000, 3000, 0));
        let fit = v.percent();
        assert!(fit < 25 && v.view().height() <= v.room().height(), "{fit}");
        assert_eq!(v.key(Key::Char('='), ctrl()), Outcome::Redraw);
        assert_eq!(v.percent(), 25);
        v.key(Key::Char('-'), ctrl());
        assert_eq!(v.percent(), 17);
        // Ctrl+0: its pixels 1:1; F fits again.
        v.key(Key::Char('0'), ctrl());
        assert_eq!((v.zoom, v.percent()), (Zoom::Percent(100), 100));
        assert_eq!(v.message.as_deref(), Some("Zoom 100 %."));
        v.key(Key::Char('f'), none());
        assert_eq!((v.zoom, v.percent()), (Zoom::Fit, fit));
        // The buttons.
        click(&mut v, Part::ActualSize);
        assert_eq!(v.percent(), 100);
        click(&mut v, Part::Fit);
        assert_eq!(v.zoom, Zoom::Fit);
        click(&mut v, Part::ZoomIn);
        assert_eq!(v.percent(), 25);
        // Another picture shows fitted.
        v.key(Key::Right, none());
        v.show(Some(plain(4000, 3000, 0)));
        assert_eq!(v.zoom, Zoom::Fit);
    }

    #[test]
    fn zoomed_past_the_window_the_arrows_the_wheel_and_a_drag_scroll_it() {
        let mut v = viewer(plain(4000, 3000, 0));
        v.key(Key::Char('0'), ctrl());
        let start = v.view();
        // The arrows scroll now, not go through the folder.
        assert_eq!(v.key(Key::Right, none()), Outcome::Redraw);
        assert_eq!(v.view().left, start.left - 48);
        v.key(Key::Down, none());
        assert_eq!(v.view().top, start.top - 48);
        assert_eq!(v.index, 1);
        // PageDown still goes on.
        assert_eq!(v.key(Key::PageDown, none()), Outcome::Load);
        v.index = 1;
        // The wheel scrolls down (toward the user), Shift across.
        let room = v.room();
        let (x, y) = (room.left + 100, room.top + 100);
        let top = v.view().top;
        v.wheel(x, y, -1, none());
        assert_eq!(v.view().top, top - 48);
        // A drag pans by as much as the pointer moved.
        let before = v.view();
        v.pointer_down(x, y, true);
        assert_eq!(v.cursor(x, y), Shape::SizeAll);
        v.pointer_move(x - 30, y - 20);
        v.pointer_up(x - 30, y - 20);
        assert_eq!((v.view().left, v.view().top), (before.left - 30, before.top - 20));
        // Ctrl+wheel zooms at the pointer: its pixel stays under it.
        let under = zoom::to_picture(v.view(), (4000, 3000), x, y);
        v.wheel(x, y, 1, ctrl());
        assert_eq!(v.percent(), 150);
        let now = zoom::to_picture(v.view(), (4000, 3000), x, y);
        assert!((now.0 - under.0).abs() <= 1 && (now.1 - under.1).abs() <= 1, "{under:?} {now:?}");
        // Fitted, the wheel goes through the folder: away, the previous.
        v.key(Key::Char('f'), none());
        assert_eq!(v.wheel(x, y, 1, none()), Outcome::Load);
        assert_eq!(v.index, 0);
    }

    #[test]
    fn copy_edit_the_folder_delete_and_close_have_their_keys_and_buttons() {
        let mut v = viewer(plain(40, 30, 0));
        assert_eq!(v.key(Key::Char('c'), ctrl()), Outcome::Copy);
        assert_eq!(v.message.as_deref(), Some("Copied to the clipboard."));
        assert_eq!(v.key(Key::Char('e'), none()), Outcome::Edit);
        assert_eq!(v.key(Key::Char('o'), none()), Outcome::OpenFolder);
        assert_eq!(v.key(Key::Delete, none()), Outcome::Delete);
        assert_eq!(v.key(Key::Escape, none()), Outcome::Close);
        assert_eq!(v.key(Key::Char('w'), ctrl()), Outcome::Close);
        for (part, outcome) in [(Part::Copy, Outcome::Copy), (Part::Edit, Outcome::Edit), (Part::OpenFolder, Outcome::OpenFolder), (Part::Delete, Outcome::Delete), (Part::Close, Outcome::Close)] {
            assert_eq!(click(&mut v, part), outcome, "{part:?}");
        }
        // A picture it cannot read: nothing to copy or edit.
        v.show(None);
        assert_eq!(v.key(Key::Char('c'), ctrl()), Outcome::Nothing);
        assert!(!item(&v, Part::Copy).enabled && item(&v, Part::Delete).enabled);
        assert!(v.spoken().contains("It cannot be shown"), "{}", v.spoken());
        // Deleted: the next shows, and with none left it closes.
        let mut v = viewer(plain(40, 30, 0));
        assert!(v.file_gone());
        assert_eq!((v.files.len(), v.name()), (2, "Screenshot 3.png"));
        assert!(v.file_gone());
        assert_eq!(v.name(), "Screenshot 1.png");
        assert!(!v.file_gone());
    }

    #[test]
    fn the_keyboard_reaches_every_button_and_a_screen_reader_hears_the_picture() {
        let mut v = viewer(plain(400, 300, 0));
        let spoken = v.spoken();
        assert!(spoken.starts_with("Pictures, Screenshot 2.png, 400 by 300 pixels, 1.9 KB, picture 2 of 3 in its folder, fitted, 100 %. Left and Right go to the previous and next picture."), "{spoken}");
        assert_eq!(v.status(), "400 \u{d7} 300 pixels  \u{b7}  1.9 KB  \u{b7}  2 of 3  \u{b7}  100 %");
        // Tab: the buttons in turn, each with its key.
        v.key(Key::Tab, none());
        assert_eq!(v.spoken(), "Previous, button, picture 2 of 3, shortcut Left");
        v.key(Key::Right, none());
        assert_eq!(v.spoken(), "Next, button, picture 2 of 3, shortcut Right");
        assert_eq!(v.key(Key::Enter, none()), Outcome::Load);
        let mut heard = Vec::new();
        for _ in 0..20 {
            v.key(Key::Tab, none());
            match v.focus.id {
                Some(_) => heard.push(v.spoken()),
                None => break,
            }
        }
        assert!(heard.contains(&"Actual size, button, shortcut Ctrl+0".to_string()), "{heard:?}");
        assert!(heard.contains(&"Delete, button, shortcut Del".to_string()), "{heard:?}");
        assert!(heard.contains(&"Close, button, shortcut Escape".to_string()), "{heard:?}");
        // Past the last, back to the picture; Esc from a button too.
        assert_eq!(v.focus.id, None);
        v.key(Key::Tab, none());
        assert_eq!(v.key(Key::Escape, none()), Outcome::Redraw);
        assert_eq!(v.focus.id, None);
        // At 200 % everything is twice as large.
        let small = viewer(plain(10, 10, 0));
        let big = Viewer::new("C:\\", files(3), 0, (2048, 1536), 56, Scale(200));
        assert_eq!(item(&big, Part::Copy).rect.height(), 2 * item(&small, Part::Copy).rect.height());
    }

    /// #2442: L and R turn what shows a quarter (the file is not
    /// touched), fitted again; the line under it says so; Ctrl+S asks the
    /// shell for a copy.
    #[test]
    fn l_and_r_turn_the_picture_a_quarter_and_ctrl_s_saves_a_copy() {
        let mut picture = plain(400, 300, 0x102030);
        picture.pixels[0] = 0xFF0000;
        let mut v = viewer(picture);
        v.key(Key::Char('0'), ctrl());
        assert_eq!(v.key(Key::Char('r'), none()), Outcome::Redraw);
        let p = v.picture.as_ref().unwrap();
        assert_eq!((p.width, p.height, v.turned, v.zoom), (300, 400, 1, Zoom::Fit));
        assert_eq!(p.pixels[299], 0xFF0000, "the top left corner is the top right now");
        assert_eq!(v.message.as_deref(), Some("Rotated right. The file is unchanged: Save a copy keeps it turned."));
        assert_eq!(v.status(), "300 \u{d7} 400 pixels  \u{b7}  1.9 KB  \u{b7}  2 of 3  \u{b7}  100 %  \u{b7}  rotated 90\u{b0}");
        v.key(Key::Char('L'), none());
        assert_eq!((v.turned, v.picture.as_ref().unwrap().pixels[0]), (0, 0xFF0000));
        assert_eq!(v.status(), "400 \u{d7} 300 pixels  \u{b7}  1.9 KB  \u{b7}  2 of 3  \u{b7}  100 %");
        assert_eq!(click(&mut v, Part::RotateLeft), Outcome::Redraw);
        assert_eq!(v.turned, 3);
        assert!(v.status().ends_with("rotated 270\u{b0}"));
        assert_eq!(click(&mut v, Part::RotateRight), Outcome::Redraw);
        assert_eq!(v.turned, 0);
        // A copy: by the key and the button.
        assert_eq!(v.key(Key::Char('s'), ctrl()), Outcome::SaveCopy);
        assert_eq!(click(&mut v, Part::SaveCopy), Outcome::SaveCopy);
        // Ctrl+R, Alt+L are not the viewer's.
        assert_eq!(v.key(Key::Char('r'), ctrl()), Outcome::Nothing);
        assert_eq!(v.turned, 0);
        // Another picture shows as its file is.
        v.key(Key::Char('r'), none());
        v.show(Some(plain(10, 10, 0)));
        assert_eq!(v.turned, 0);
        // Nothing to turn or save where there is no picture.
        v.show(None);
        assert_eq!(v.key(Key::Char('r'), none()), Outcome::Nothing);
        assert_eq!(v.key(Key::Char('s'), ctrl()), Outcome::Nothing);
        assert!(!item(&v, Part::RotateLeft).enabled && !item(&v, Part::SaveCopy).enabled);
    }

    /// #2442: F11 shows the picture alone on the whole screen; F11 or
    /// Escape goes back to the window where it was, a second Escape
    /// closes.
    #[test]
    fn f11_shows_the_picture_on_the_whole_screen_and_escape_goes_back() {
        let mut v = viewer(plain(4000, 3000, 0x2060A0));
        let window = v.rect;
        let fitted = v.view();
        assert_eq!(v.key(Key::F11, none()), Outcome::Redraw);
        assert_eq!((v.rect, v.full), (Rect::sized(0, 0, 1024, 768), Some(window)));
        assert_eq!(v.canvas(), v.rect, "no caption, toolbar or line");
        assert!(v.items().is_empty());
        assert!(v.view().width() > fitted.width() && v.view().width() <= 1024 && v.view().height() <= 768);
        // The keys still work: the next picture, a turn; Tab has nowhere to go.
        assert_eq!(v.key(Key::Right, none()), Outcome::Load);
        assert_eq!(v.key(Key::Tab, none()), Outcome::Nothing);
        assert_eq!(v.key(Key::Char('r'), none()), Outcome::Redraw);
        assert!(v.spoken().contains("On the whole screen: F11 or Escape goes back to the window."));
        // Painted: black around the picture, to the screen's corners.
        let mut target = Surface::new(1024, 768, 32);
        target.pixels.fill(0x777777);
        let clip = crate::win32::gfx::Region::from_rect(target.bounds());
        v.paint(&mut Painter { surface: &mut target, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() }, true);
        let view = v.view();
        let at = |x: i32, y: i32| target.pixels[(y * 1024 + x) as usize];
        assert_eq!((at(0, 0), at(1023, 767)), (0, 0));
        assert_eq!(at(view.left + view.width() / 2, view.top + view.height() / 2), 0x2060A0);
        // Escape: back in its window, not closed; then it closes.
        assert_eq!(v.key(Key::Escape, none()), Outcome::Redraw);
        assert_eq!((v.rect, v.full), (window, None));
        assert_eq!(v.key(Key::Escape, none()), Outcome::Close);
        // The button, and F11 back.
        assert_eq!(click(&mut v, Part::FullScreen), Outcome::Redraw);
        assert!(v.full.is_some());
        v.key(Key::F11, none());
        assert_eq!((v.rect, v.full), (window, None));
    }

    /// #2442: the buttons under the picture are in its line, at the
    /// right, inside the window, clear of each other, and the keyboard
    /// reaches them; a file that cannot be shown says why.
    #[test]
    fn the_buttons_under_the_picture_are_laid_out_in_its_line_and_a_problem_is_said() {
        for (screen, taskbar, scale) in [((1024, 768), 28, Scale::NORMAL), ((1920, 1080), 28, Scale::NORMAL), ((2048, 1536), 56, Scale(200))] {
            let mut v = Viewer::new("C:\\", files(3), 0, screen, taskbar, scale);
            v.show(Some(plain(40, 30, 0)));
            let under: Vec<Item<Part>> = UNDER.iter().map(|p| item(&v, *p)).collect();
            for pair in under.windows(2) {
                assert!(pair[0].rect.right < pair[1].rect.left, "{:?} before {:?}", pair[0].id, pair[1].id);
            }
            for i in &under {
                assert!(i.rect.left > v.rect.left + v.rect.width() / 3 && i.rect.right < v.rect.right && i.rect.top > v.canvas().bottom && i.rect.bottom < v.rect.bottom, "{:?} {:?} in {:?}", i.id, i.rect, v.rect);
            }
            // The toolbar's own buttons stay inside the window too.
            assert!(item(&v, Part::Delete).rect.right < v.rect.right, "{screen:?}");
        }
        let mut v = viewer(plain(40, 30, 0));
        let mut heard = Vec::new();
        for _ in 0..20 {
            v.key(Key::Tab, none());
            match v.focus.id {
                Some(_) => heard.push(v.spoken()),
                None => break,
            }
        }
        for words in ["Rotate left, button, shortcut L", "Rotate right, button, shortcut R", "Save a copy, button, as a PNG file beside it, shortcut Ctrl+S", "Full screen, button, shortcut F11"] {
            assert!(heard.contains(&words.to_string()), "{words}: {heard:?}");
        }
        // Why a file is not shown: in the window and for a screen reader.
        v.show_problem(load::Problem::TooLarge { width: 8000, height: 8000 });
        assert!(v.picture.is_none());
        assert!(v.spoken().contains("This picture is too large to show: 8000 \u{d7} 8000 pixels (64 megapixels)."), "{}", v.spoken());
        let mut target = Surface::new(1024, 768, 32);
        let clip = crate::win32::gfx::Region::from_rect(target.bounds());
        v.paint(&mut Painter { surface: &mut target, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() }, true);
        let c = v.canvas();
        let ink = (c.top..c.bottom).flat_map(|y| (c.left..c.right).map(move |x| (x, y))).filter(|&(x, y)| target.pixels[(y * 1024 + x) as usize] != theme::well()).count();
        assert!(ink > 200, "the words are drawn: {ink}");
        // The next picture read shows, the problem gone.
        v.show(Some(plain(10, 10, 0)));
        assert!(v.problem.is_none());
    }

    #[test]
    fn it_paints_the_picture_fitted_in_its_window() {
        let mut picture = plain(800, 600, 0x2060A0);
        picture.pixels[0] = 0xFF0000;
        let v = viewer(picture);
        let mut target = Surface::new(1024, 768, 32);
        let clip = crate::win32::gfx::Region::from_rect(target.bounds());
        v.paint(&mut Painter { surface: &mut target, clip: clip.clone(), ox: 0, oy: 0, mirror: None, zoom: Default::default() }, true);
        let view = v.view();
        assert!(view.width() < 800);
        let at = |x: i32, y: i32| target.pixels[(y * 1024 + x) as usize];
        assert_eq!(at(view.left + view.width() / 2, view.top + view.height() / 2), 0x2060A0);
        // Painted again from what it kept: the same.
        let first = target.pixels.clone();
        v.paint(&mut Painter { surface: &mut target, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() }, true);
        assert_eq!(target.pixels, first);
    }
}
