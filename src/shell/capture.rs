//! Screenshots (#504): the screen frozen under a dimmed overlay, a
//! toolbar at the top, and the part the user picks: a region they drag
//! (or move and size with the keys), a window, or the whole screen.
//!
//! How it behaves, and why (docs/screenshots-tool.md has more):
//! - **Frozen, as Windows' Snipping Tool (Win+Shift+S):** the screen
//!   stops while the user picks, so a tooltip or an animation is caught
//!   as it was when the key went down. macOS's Cmd+Shift+5 shows the live
//!   screen instead; a frozen one is what is captured, so what the user
//!   sees is what they get.
//! - **Region:** a drag draws one, and letting go captures it at once
//!   (Snipping Tool, Cmd+Shift+4); a click without a drag captures the
//!   window under the pointer (ShareX). The last region is offered again
//!   (Cmd+Shift+5): its handles and inside move and size it with the
//!   mouse, the arrows move it, Shift+arrows size it (Ctrl: ten pixels at
//!   a time), and Enter captures it. Its size shows by it, in pixels.
//! - **Window:** the window under the pointer lights up; a click takes
//!   it. From the keyboard, the front window is first and the arrows go
//!   through the others. Space switches between region and window, as in
//!   Cmd+Shift+4.
//! - **Full screen:** the screen under the pointer (one of several,
//!   #23): a click or Enter takes it.
//! - **A delay** (3, 5 or 10 seconds) and **the pointer in the picture**
//!   are on the toolbar and kept for next time. With a delay, the
//!   overlay goes once the part is picked, and the part is captured
//!   when the time is up, so a menu can be opened meanwhile.
//! - **The keyboard alone does everything:** Tab goes to the toolbar
//!   (and back to the screen), R, W and F pick the mode, D the delay, P
//!   the pointer; Esc cancels from anywhere. Each state has words for a
//!   screen reader ([`Session::spoken`]).
//! - **At the user's scale** the toolbar, the handles and the text grow;
//!   the picture is always the screen's own pixels, never scaled.
//!
//! Pure: the session is a function of the frozen screen and the input;
//! the shell keeps the files, the clipboard and the notice
//! (`screenshots`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::icons::Bitmap;
use super::panel::{self, Focus, Item, Role, Scale, TEXT};
use super::{Key, Mods};
use crate::win32::cursor::Shape;
use crate::win32::gfx::{Rect, Rgb, Surface};
use crate::win32::theme;
use crate::win32::user::Painter;

// ── What is captured, and how ────────────────────────────────────────────

/// What the user picks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Region,
    Window,
    Screen,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Region, Mode::Window, Mode::Screen];

    pub fn name(self) -> &'static str {
        match self {
            Self::Region => "Region",
            Self::Window => "Window",
            Self::Screen => "Full screen",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Region => "region",
            Self::Window => "window",
            Self::Screen => "screen",
        }
    }
}

/// The delays offered, in seconds (Snipping Tool's 3, 5 and 10).
pub const DELAYS: [u32; 4] = [0, 3, 5, 10];

/// The delay in words.
pub fn delay_words(seconds: u32) -> String {
    match seconds {
        0 => "No delay".into(),
        s => format!("{s} seconds"),
    }
}

/// The user's choices, kept for next time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub mode: Mode,
    /// Seconds to wait once the part is picked (one of [`DELAYS`]).
    pub delay: u32,
    /// Draw the pointer into the picture.
    pub pointer: bool,
    /// Open the picture in the markup window once taken (#615).
    pub edit: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { mode: Mode::Region, delay: 0, pointer: false, edit: false }
    }
}

impl Options {
    /// As kept in the registry: `mode=region;delay=3;pointer=1;edit=0`.
    pub fn to_text(self) -> String {
        format!("mode={};delay={};pointer={};edit={}", self.mode.key(), self.delay, self.pointer as u8, self.edit as u8)
    }

    /// From [`Options::to_text`]'s text; what is missing or wrong is the
    /// default.
    pub fn parse(text: &str) -> Self {
        let mut options = Self::default();
        for pair in text.split(';') {
            let Some((name, value)) = pair.split_once('=') else { continue };
            match name.trim() {
                "mode" => options.mode = Mode::ALL.into_iter().find(|m| m.key() == value.trim()).unwrap_or(options.mode),
                "delay" => options.delay = value.trim().parse().ok().filter(|d| DELAYS.contains(d)).unwrap_or(0),
                "pointer" => options.pointer = value.trim() == "1",
                "edit" => options.edit = value.trim() == "1",
                _ => {}
            }
        }
        options
    }

    /// The next delay of [`DELAYS`], round to none.
    pub fn next_delay(self) -> u32 {
        let at = DELAYS.iter().position(|&d| d == self.delay).unwrap_or(0);
        DELAYS[(at + 1) % DELAYS.len()]
    }
}

/// A window the user can pick: where it is on the screen, its title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub rect: Rect,
    pub title: String,
}

/// The screen as it was when the capture began.
#[derive(Clone, Debug)]
pub struct Frozen {
    pub image: Surface,
    /// The pointer then: where, and its shape.
    pub pointer: (i32, i32),
    pub shape: Shape,
    /// The top-level windows shown, the front one first.
    pub windows: Vec<Target>,
    /// The one in use (Alt+Print Screen takes it), if any is.
    pub active: Option<usize>,
    /// The screens, in the desktop's coordinates (one until #23).
    pub monitors: Vec<Rect>,
}

impl Frozen {
    /// The screen bounds: every monitor.
    pub fn bounds(&self) -> Rect {
        let all = self.monitors.iter().fold(None::<Rect>, |acc, m| Some(acc.map_or(*m, |a| a.union(m))));
        all.unwrap_or_else(|| self.image.bounds()).intersect(&self.image.bounds())
    }

    /// The monitor at (x, y), else the first.
    pub fn monitor_at(&self, x: i32, y: i32) -> usize {
        self.monitors.iter().position(|m| m.contains(x, y)).unwrap_or(0)
    }

    fn monitor(&self, index: usize) -> Rect {
        self.monitors.get(index).copied().unwrap_or_else(|| self.image.bounds())
    }

    /// The front window at (x, y), if any.
    pub fn window_at(&self, x: i32, y: i32) -> Option<usize> {
        self.windows.iter().position(|w| w.rect.contains(x, y))
    }
}

/// What is to be captured: a part of the screen, what it is (for the
/// notice), and whether the pointer goes in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shot {
    pub rect: Rect,
    pub what: String,
    pub pointer: bool,
}

/// The picture of `shot` from the frozen screen: its pixels as they are
/// (cut to the screen), with the pointer drawn in if asked. None when
/// nothing of it is on the screen.
pub fn picture(frozen: &Frozen, shot: &Shot) -> Option<Surface> {
    let rect = shot.rect.intersect(&frozen.image.bounds());
    if rect.is_empty() {
        return None;
    }
    let mut out = Surface::new(rect.width(), rect.height(), 32);
    let source = &frozen.image;
    for y in 0..rect.height() {
        let from = ((rect.top + y) * source.width + rect.left) as usize;
        let to = (y * rect.width()) as usize;
        out.pixels[to..to + rect.width() as usize].copy_from_slice(&source.pixels[from..from + rect.width() as usize]);
    }
    if shot.pointer {
        let (w, h) = (out.width, out.height);
        frozen.shape.draw((frozen.pointer.0 - rect.left, frozen.pointer.1 - rect.top), |x, y, colour| {
            if x >= 0 && y >= 0 && x < w && y < h {
                out.pixels[(y * w + x) as usize] = colour;
            }
        });
    }
    Some(out)
}

/// A small copy of `image` for a notice: at most `max` (width, height),
/// its shape kept, each pixel the average of those it covers. Never
/// larger than the picture.
pub fn thumbnail(image: &Surface, max: (i32, i32)) -> Bitmap {
    let (w, h) = (image.width.max(1), image.height.max(1));
    // The scale that fits both ways, as a fraction (never above 1).
    let (tw, th) = if w * max.1 > h * max.0 { (max.0.min(w), (h * max.0.min(w) / w).max(1)) } else { ((w * max.1.min(h) / h).max(1), max.1.min(h)) };
    let mut pixels = Vec::with_capacity((tw * th) as usize);
    for ty in 0..th {
        let (y0, y1) = (ty * h / th, ((ty + 1) * h / th).max(ty * h / th + 1));
        for tx in 0..tw {
            let (x0, x1) = (tx * w / tw, ((tx + 1) * w / tw).max(tx * w / tw + 1));
            let (mut r, mut g, mut b, mut n) = (0u64, 0u64, 0u64, 0u64);
            for y in y0..y1.min(h) {
                for x in x0..x1.min(w) {
                    let p = image.pixels[(y * w + x) as usize];
                    r += (p >> 16 & 0xFF) as u64;
                    g += (p >> 8 & 0xFF) as u64;
                    b += (p & 0xFF) as u64;
                    n += 1;
                }
            }
            let n = n.max(1);
            pixels.push(Some(((r / n) as u32) << 16 | ((g / n) as u32) << 8 | (b / n) as u32));
        }
    }
    Bitmap { width: tw, height: th, pixels }
}

/// The file a screenshot is saved as, by the local time it was taken:
/// "Screenshot 2026-12-17 101530.png", as Snipping Tool names them.
pub fn file_stem(year: u16, month: u16, day: u16, hour: u16, minute: u16, second: u16) -> String {
    format!("Screenshot {year:04}-{month:02}-{day:02} {hour:02}{minute:02}{second:02}")
}

/// A BMP file of `image` (24 bits a pixel), for "Save as" with .bmp: what
/// Windows 95's Paint opens.
pub fn bmp_file(image: &Surface) -> Vec<u8> {
    let dib = crate::win32::clipboard::surface_to_dib(image);
    let mut out = Vec::with_capacity(14 + dib.len());
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((14 + dib.len()) as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(14u32 + 40).to_le_bytes());
    out.extend_from_slice(&dib);
    out
}

/// A PNG file of `image`.
pub fn png_file(image: &Surface) -> Vec<u8> {
    crate::win32::png::encode(image.width as u32, image.height as u32, &image.pixels, 6)
}

/// A picture from a PNG file (a saved screenshot, to copy again).
pub fn from_png(data: &[u8]) -> Option<Surface> {
    let rgba = crate::win32::png::decode(data)?;
    let mut out = Surface::new(rgba.width as i32, rgba.height as i32, 32);
    for (to, p) in out.pixels.iter_mut().zip(&rgba.pixels) {
        *to = (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32;
    }
    Some(out)
}

/// Put `image` on `clipboard` (the session's), as a program would: CF_DIB
/// (programs get CF_BITMAP and CF_DIBV5 made from it) and "PNG", the
/// registered format Office, browsers and chat programs paste. One whole
/// change by the shell, so clipboard history keeps it as an image (#503),
/// and the programs watching the clipboard hear of it (#614).
/// Its sequence number then (the markup window keeps the clipboard up to
/// date while it is still this picture, #615).
pub fn copy_picture(clipboard: &crate::win32::clipboard::SystemClipboard, image: &Surface, png: &[u8]) -> u32 {
    use crate::win32::clipboard::{ClipFormat, CF_DIB};
    let dib = crate::win32::clipboard::surface_to_dib(image);
    clipboard.replace_from_shell(vec![(ClipFormat::Standard(CF_DIB), dib), (ClipFormat::Named("PNG".into()), png.to_vec())])
}

/// The clipboard's sequence number now.
pub fn clipboard_sequence(clipboard: &crate::win32::clipboard::SystemClipboard) -> u32 {
    clipboard.with(|clip| clip.sequence)
}

/// A picture from a PNG or BMP file.
pub fn from_file(data: &[u8]) -> Option<Surface> {
    if data.starts_with(b"BM") && data.len() > 14 {
        return crate::win32::clipboard::dib_to_surface(&data[14..]);
    }
    from_png(data)
}

// ── The overlay ──────────────────────────────────────────────────────────

// Sizes at 100 %.
const BAR_TOP: i32 = 12;
const BAR_PAD: i32 = 6;
const BUTTON_H: i32 = 32;
const GAP: i32 = 4;
/// A handle's half side, and how near the pointer must be to take one.
const HANDLE: i32 = 4;
const GRAB: i32 = 7;
/// A drag shorter than this (both ways) is a click.
const CLICK: i32 = 3;
/// What the keys move with Ctrl.
const BIG_STEP: i32 = 10;

/// A part of the toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Mode(Mode),
    Delay,
    Pointer,
    /// Open the picture in the markup window once taken (#615).
    Edit,
    Close,
}

/// Which edges a drag on the selection's border moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edges {
    pub left: bool,
    pub top: bool,
    pub right: bool,
    pub bottom: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drag {
    None,
    /// A new region, from where the button went down.
    Drawing { anchor: (i32, i32) },
    /// The selection moved: from where, as it was.
    Moving { from: (i32, i32), start: Rect },
    Sizing { edges: Edges, from: (i32, i32), start: Rect },
}

/// What a step of the session comes to.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Nothing,
    Redraw,
    /// Esc, or the toolbar's ×.
    Cancel,
    /// Take this (after the delay, if there is one).
    Capture(Shot),
}

/// The overlay while the user picks.
#[derive(Clone, Debug)]
pub struct Session {
    pub frozen: Frozen,
    /// The frozen screen at half brightness, made once.
    dimmed: Surface,
    pub options: Options,
    /// The region (region mode).
    pub selection: Option<Rect>,
    /// The window picked (window mode), by its index in `frozen.windows`.
    pub window: Option<usize>,
    /// The screen picked (full-screen mode).
    pub monitor: usize,
    drag: Drag,
    /// The toolbar's part with the keyboard (none: the screen has it).
    pub focus: Focus<Part>,
    hot: Option<Part>,
    pointer: (i32, i32),
    scale: Scale,
}

impl Session {
    /// The overlay over `frozen`, with the user's `options` and the region
    /// they used last (if it is still on the screen).
    pub fn new(frozen: Frozen, options: Options, last: Option<Rect>, scale: Scale) -> Self {
        let mut dimmed = frozen.image.clone();
        for p in &mut dimmed.pixels {
            *p = (*p >> 1) & 0x7F7F7F;
        }
        let pointer = frozen.pointer;
        let monitor = frozen.monitor_at(pointer.0, pointer.1);
        let bounds = frozen.bounds();
        let selection = last.map(|r| r.intersect(&bounds)).filter(|r| r.width() >= CLICK && r.height() >= CLICK);
        let window = frozen.window_at(pointer.0, pointer.1).or((!frozen.windows.is_empty()).then_some(0));
        Self { frozen, dimmed, options, selection, window, monitor, drag: Drag::None, focus: Focus::default(), hot: None, pointer, scale }
    }

    pub fn scale(&self) -> Scale {
        self.scale
    }

    /// The monitor the toolbar is on: the one the pointer is on.
    fn bar_monitor(&self) -> Rect {
        self.frozen.monitor(self.frozen.monitor_at(self.pointer.0, self.pointer.1))
    }

    /// The toolbar's parts, in reading order, and the bar round them.
    pub fn toolbar(&self) -> (Rect, Vec<Item<Part>>) {
        let s = self.scale;
        let screen = self.bar_monitor();
        let labels: Vec<(Part, String, Role, String)> = vec![
            (Part::Mode(Mode::Region), Mode::Region.name().into(), Role::Toggle, self.mode_state(Mode::Region)),
            (Part::Mode(Mode::Window), Mode::Window.name().into(), Role::Toggle, self.mode_state(Mode::Window)),
            (Part::Mode(Mode::Screen), Mode::Screen.name().into(), Role::Toggle, self.mode_state(Mode::Screen)),
            (Part::Delay, "Delay".into(), Role::Button, delay_words(self.options.delay)),
            (Part::Pointer, "Include pointer".into(), Role::Toggle, if self.options.pointer { "On".into() } else { "Off".into() }),
            (Part::Edit, "Edit after capture".into(), Role::Toggle, if self.options.edit { "On".into() } else { "Off".into() }),
            (Part::Close, "Cancel".into(), Role::Button, String::new()),
        ];
        let widths: Vec<i32> = labels.iter().map(|(part, name, _, _)| match part {
            Part::Close => s.px(BUTTON_H),
            _ => panel::width(&self.label(*part, name), false, TEXT, s) + s.px(24),
        }).collect();
        let gap = s.px(GAP);
        let pad = s.px(BAR_PAD);
        let total: i32 = widths.iter().sum::<i32>() + gap * (widths.len() as i32 - 1) + 2 * pad;
        let left = screen.left + (screen.width() - total) / 2;
        let bar = Rect::sized(left.max(screen.left), screen.top + s.px(BAR_TOP), total, s.px(BUTTON_H) + 2 * pad);
        let mut x = bar.left + pad;
        let mut items = Vec::new();
        for ((part, name, role, state), w) in labels.into_iter().zip(widths) {
            items.push(Item::new(part, Rect::sized(x, bar.top + pad, w, s.px(BUTTON_H)), role, name, state));
            x += w + gap;
        }
        (bar, items)
    }

    fn mode_state(&self, mode: Mode) -> String {
        if self.options.mode == mode { "On".into() } else { "Off".into() }
    }

    /// What a toolbar button shows.
    fn label(&self, part: Part, name: &str) -> String {
        match part {
            Part::Delay => delay_words(self.options.delay),
            Part::Pointer => format!("Pointer: {}", if self.options.pointer { "on" } else { "off" }),
            Part::Edit => format!("Then edit: {}", if self.options.edit { "on" } else { "off" }),
            _ => name.into(),
        }
    }

    /// The part the toolbar has at (x, y).
    fn part_at(&self, x: i32, y: i32) -> Option<Part> {
        panel::hit(&self.toolbar().1, x, y)
    }

    /// Whether (x, y) is on the toolbar.
    pub fn on_toolbar(&self, x: i32, y: i32) -> bool {
        self.toolbar().0.contains(x, y)
    }

    /// What is lit: the region, the window or the screen picked.
    pub fn lit(&self) -> Option<Rect> {
        let bounds = self.frozen.bounds();
        match self.options.mode {
            Mode::Region => self.selection,
            Mode::Window => self.window.and_then(|i| self.frozen.windows.get(i)).map(|w| w.rect.intersect(&bounds)),
            Mode::Screen => Some(self.frozen.monitor(self.monitor)),
        }
    }

    /// The shot of what is lit.
    fn shot(&self) -> Option<Shot> {
        let rect = self.lit().filter(|r| !r.is_empty())?;
        let what = match self.options.mode {
            Mode::Region => "Region".to_string(),
            Mode::Window => self.window.and_then(|i| self.frozen.windows.get(i)).map(|w| w.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| "Window".into()),
            Mode::Screen => "Full screen".into(),
        };
        Some(Shot { rect, what, pointer: self.options.pointer })
    }

    fn capture(&self) -> Outcome {
        self.shot().map_or(Outcome::Nothing, Outcome::Capture)
    }

    pub fn set_mode(&mut self, mode: Mode) -> Outcome {
        self.options.mode = mode;
        self.drag = Drag::None;
        // Full screen with one screen: nothing more to pick (Snipping
        // Tool's full-screen button captures at once).
        if mode == Mode::Screen && self.frozen.monitors.len() <= 1 && self.hot == Some(Part::Mode(Mode::Screen)) {
            return self.capture();
        }
        Outcome::Redraw
    }

    /// A region for the keys to move when there is none: the middle half
    /// of the screen the pointer is on.
    fn default_region(&self) -> Rect {
        let m = self.frozen.monitor(self.monitor);
        Rect::sized(m.left + m.width() / 4, m.top + m.height() / 4, (m.width() / 2).max(1), (m.height() / 2).max(1))
    }

    /// The region's border at (x, y): which edges a drag there moves.
    pub fn edges_at(&self, x: i32, y: i32) -> Option<Edges> {
        let r = self.selection?;
        let grab = self.scale.px(GRAB);
        if x < r.left - grab || x >= r.right + grab || y < r.top - grab || y >= r.bottom + grab {
            return None;
        }
        let near = |a: i32, b: i32| (a - b).abs() <= grab;
        let edges = Edges { left: near(x, r.left), top: near(y, r.top), right: near(x, r.right - 1), bottom: near(y, r.bottom - 1) };
        (edges.left || edges.top || edges.right || edges.bottom).then_some(edges)
    }

    /// Keep a rectangle on the screen, at least a pixel each way.
    fn clamp(&self, r: Rect) -> Rect {
        let b = self.frozen.bounds();
        let w = r.width().clamp(1, b.width());
        let h = r.height().clamp(1, b.height());
        let left = r.left.clamp(b.left, b.right - w);
        let top = r.top.clamp(b.top, b.bottom - h);
        Rect::sized(left, top, w, h)
    }

    // ── The pointer ──────────────────────────────────────────────────────

    /// The pointer's shape at (x, y).
    pub fn cursor(&self, x: i32, y: i32) -> Shape {
        if self.on_toolbar(x, y) {
            return Shape::Arrow;
        }
        match (self.options.mode, self.drag) {
            (_, Drag::Moving { .. }) => Shape::SizeAll,
            (Mode::Region, Drag::Sizing { edges, .. }) => edge_shape(edges),
            (Mode::Region, Drag::Drawing { .. }) => Shape::Cross,
            (Mode::Region, Drag::None) => match self.edges_at(x, y) {
                Some(edges) => edge_shape(edges),
                None if self.selection.is_some_and(|r| r.contains(x, y)) => Shape::SizeAll,
                None => Shape::Cross,
            },
            _ => Shape::Arrow,
        }
    }

    pub fn pointer_move(&mut self, x: i32, y: i32) -> Outcome {
        self.pointer = (x, y);
        let b = self.frozen.bounds();
        let (cx, cy) = (x.clamp(b.left, b.right - 1), y.clamp(b.top, b.bottom - 1));
        let hot = self.part_at(x, y);
        let mut changed = core::mem::replace(&mut self.hot, hot) != hot;
        match self.drag {
            Drag::Drawing { anchor } => {
                self.selection = Some(Rect::new(anchor.0.min(cx), anchor.1.min(cy), anchor.0.max(cx) + 1, anchor.1.max(cy) + 1));
                changed = true;
            }
            Drag::Moving { from, start } => {
                self.selection = Some(self.clamp(start.offset(x - from.0, y - from.1)));
                changed = true;
            }
            Drag::Sizing { edges, from, start } => {
                let (dx, dy) = (x - from.0, y - from.1);
                let mut r = start;
                if edges.left {
                    r.left = (r.left + dx).min(start.right - 1);
                }
                if edges.right {
                    r.right = (r.right + dx).max(start.left + 1);
                }
                if edges.top {
                    r.top = (r.top + dy).min(start.bottom - 1);
                }
                if edges.bottom {
                    r.bottom = (r.bottom + dy).max(start.top + 1);
                }
                self.selection = Some(r.intersect(&b));
                changed = true;
            }
            Drag::None => match self.options.mode {
                Mode::Window if !self.on_toolbar(x, y) => {
                    let at = self.frozen.window_at(x, y);
                    changed |= core::mem::replace(&mut self.window, at) != at;
                }
                Mode::Screen => {
                    let at = self.frozen.monitor_at(x, y);
                    changed |= core::mem::replace(&mut self.monitor, at) != at;
                }
                _ => {}
            },
        }
        if changed { Outcome::Redraw } else { Outcome::Nothing }
    }

    /// The left button down at (x, y) (the right one cancels, as in
    /// Snipping Tool).
    pub fn pointer_down(&mut self, x: i32, y: i32, left: bool) -> Outcome {
        if !left {
            return Outcome::Cancel;
        }
        self.pointer = (x, y);
        self.focus.ring = false;
        if let Some(part) = self.part_at(x, y) {
            self.hot = Some(part);
            return self.activate(part);
        }
        if self.on_toolbar(x, y) {
            return Outcome::Nothing;
        }
        match self.options.mode {
            Mode::Region => {
                self.drag = match (self.edges_at(x, y), self.selection) {
                    (Some(edges), Some(start)) => Drag::Sizing { edges, from: (x, y), start },
                    (None, Some(start)) if start.contains(x, y) => Drag::Moving { from: (x, y), start },
                    _ => Drag::Drawing { anchor: (x, y) },
                };
                Outcome::Redraw
            }
            Mode::Window => {
                self.window = self.frozen.window_at(x, y);
                self.capture()
            }
            Mode::Screen => {
                self.monitor = self.frozen.monitor_at(x, y);
                self.capture()
            }
        }
    }

    pub fn pointer_up(&mut self, x: i32, y: i32) -> Outcome {
        self.pointer_move(x, y);
        match core::mem::replace(&mut self.drag, Drag::None) {
            Drag::Drawing { anchor } => {
                if (x - anchor.0).abs() < CLICK && (y - anchor.1).abs() < CLICK {
                    // A click: the window under it, as ShareX does.
                    self.selection = None;
                    return match self.frozen.window_at(x, y) {
                        Some(i) => {
                            let w = &self.frozen.windows[i];
                            let rect = w.rect.intersect(&self.frozen.bounds());
                            let what = if w.title.is_empty() { "Window".into() } else { w.title.clone() };
                            if rect.is_empty() { Outcome::Redraw } else { Outcome::Capture(Shot { rect, what, pointer: self.options.pointer }) }
                        }
                        None => Outcome::Redraw,
                    };
                }
                self.capture()
            }
            Drag::None => Outcome::Nothing,
            // Moved or sized: kept to adjust, Enter takes it.
            _ => Outcome::Redraw,
        }
    }

    fn activate(&mut self, part: Part) -> Outcome {
        match part {
            Part::Mode(mode) => self.set_mode(mode),
            Part::Delay => {
                self.options.delay = self.options.next_delay();
                Outcome::Redraw
            }
            Part::Pointer => {
                self.options.pointer = !self.options.pointer;
                Outcome::Redraw
            }
            Part::Edit => {
                self.options.edit = !self.options.edit;
                Outcome::Redraw
            }
            Part::Close => Outcome::Cancel,
        }
    }

    // ── The keyboard ─────────────────────────────────────────────────────

    pub fn key(&mut self, key: Key, mods: Mods) -> Outcome {
        if key == Key::Escape {
            return Outcome::Cancel;
        }
        let (_, items) = self.toolbar();
        // Tab goes through the toolbar, and from its last part back to
        // the screen (and the other way with Shift).
        if key == Key::Tab {
            let current = self.focus.index(&items);
            let next = panel::tab(&items, current, mods.shift);
            let wrapped = match (current, next) {
                (Some(c), Some(n)) => if mods.shift { n > c } else { n < c },
                _ => false,
            };
            self.focus = if wrapped { Focus::default() } else { Focus { id: next.map(|n| items[n].id), ring: true } };
            return Outcome::Redraw;
        }
        if let Some(part) = self.focus.id {
            match key {
                Key::Enter | Key::Char(' ') => {
                    self.focus.ring = true;
                    // (Full screen from the keyboard does not capture at
                    // once: Enter on the screen does.)
                    self.hot = None;
                    return self.activate(part);
                }
                Key::Left | Key::Right | Key::Home | Key::End | Key::Up | Key::Down => {
                    let at = self.focus.index(&items).unwrap_or(0);
                    let to = match key {
                        Key::Left | Key::Up => at.checked_sub(1).unwrap_or(items.len() - 1),
                        Key::Right | Key::Down => (at + 1) % items.len(),
                        Key::Home => 0,
                        _ => items.len() - 1,
                    };
                    self.focus = Focus { id: Some(items[to].id), ring: true };
                    return Outcome::Redraw;
                }
                _ => {}
            }
        }
        // The shortcuts, wherever the keyboard is.
        if !mods.ctrl && !mods.alt {
            match key {
                Key::Char('r' | 'R') => return self.set_mode(Mode::Region),
                Key::Char('w' | 'W') => return self.set_mode(Mode::Window),
                Key::Char('f' | 'F') => return self.set_mode(Mode::Screen),
                Key::Char('d' | 'D') => return self.activate(Part::Delay),
                Key::Char('p' | 'P') => return self.activate(Part::Pointer),
                Key::Char('e' | 'E') => return self.activate(Part::Edit),
                // Space: region and window, the one for the other (macOS).
                Key::Char(' ') => {
                    let mode = if self.options.mode == Mode::Window { Mode::Region } else { Mode::Window };
                    return self.set_mode(mode);
                }
                _ => {}
            }
        }
        match self.options.mode {
            Mode::Region => self.region_key(key, mods),
            Mode::Window => {
                let count = self.frozen.windows.len();
                match key {
                    Key::Enter => self.capture(),
                    Key::Up | Key::Left | Key::Down | Key::Right | Key::Home | Key::End if count > 0 => {
                        let at = self.window.unwrap_or(0);
                        self.window = Some(match key {
                            Key::Up | Key::Left => (at + count - 1) % count,
                            Key::Down | Key::Right => (at + 1) % count,
                            Key::Home => 0,
                            _ => count - 1,
                        });
                        Outcome::Redraw
                    }
                    _ => Outcome::Nothing,
                }
            }
            Mode::Screen => {
                let count = self.frozen.monitors.len().max(1);
                match key {
                    Key::Enter => self.capture(),
                    Key::Left | Key::Up => {
                        self.monitor = (self.monitor + count - 1) % count;
                        Outcome::Redraw
                    }
                    Key::Right | Key::Down => {
                        self.monitor = (self.monitor + 1) % count;
                        Outcome::Redraw
                    }
                    _ => Outcome::Nothing,
                }
            }
        }
    }

    /// Region mode's keys: Enter takes the region (or makes one), the
    /// arrows move it, Shift+arrows size it from its bottom-right corner,
    /// Ctrl a bigger step, Ctrl+A the whole screen.
    fn region_key(&mut self, key: Key, mods: Mods) -> Outcome {
        if matches!(key, Key::Char('a' | 'A')) && mods.ctrl {
            self.selection = Some(self.frozen.monitor(self.monitor));
            return Outcome::Redraw;
        }
        let arrow = matches!(key, Key::Left | Key::Right | Key::Up | Key::Down);
        if key != Key::Enter && !arrow {
            return Outcome::Nothing;
        }
        let Some(r) = self.selection else {
            // No region yet: the keys make one to move.
            self.selection = Some(self.default_region());
            return Outcome::Redraw;
        };
        if key == Key::Enter {
            return self.capture();
        }
        let step = if mods.ctrl { self.scale.px(BIG_STEP).max(BIG_STEP) } else { 1 };
        let (dx, dy) = match key {
            Key::Left => (-step, 0),
            Key::Right => (step, 0),
            Key::Up => (0, -step),
            _ => (0, step),
        };
        let b = self.frozen.bounds();
        self.selection = Some(if mods.shift {
            let right = (r.right + dx).clamp(r.left + 1, b.right);
            let bottom = (r.bottom + dy).clamp(r.top + 1, b.bottom);
            Rect::new(r.left, r.top, right, bottom)
        } else {
            self.clamp(r.offset(dx, dy))
        });
        Outcome::Redraw
    }

    // ── Words ────────────────────────────────────────────────────────────

    /// What a screen reader says now: the toolbar's part with the
    /// keyboard, else what is picked and the keys that work.
    pub fn spoken(&self) -> String {
        let (_, items) = self.toolbar();
        if let Some(item) = self.focus.item(&items) {
            return panel::describe(item);
        }
        let mut words = format!("Screen capture, {}. ", self.options.mode.name().to_ascii_lowercase());
        match self.options.mode {
            Mode::Region => match self.selection {
                Some(r) => words.push_str(&format!(
                    "Selected {} by {} pixels at {}, {}. Enter captures it, the arrow keys move it, Shift and the arrow keys size it.",
                    r.width(),
                    r.height(),
                    r.left,
                    r.top
                )),
                None => words.push_str("Drag to select an area, or press an arrow key for one to move with the keys."),
            },
            Mode::Window => match self.window.and_then(|i| self.frozen.windows.get(i).map(|w| (i, w))) {
                Some((i, w)) => words.push_str(&format!(
                    "{}, window {} of {}. Enter captures it, the arrow keys pick another.",
                    if w.title.is_empty() { "Untitled" } else { &w.title },
                    i + 1,
                    self.frozen.windows.len()
                )),
                None => words.push_str("No window to capture."),
            },
            Mode::Screen => {
                if self.frozen.monitors.len() > 1 {
                    words.push_str(&format!("Screen {} of {}. ", self.monitor + 1, self.frozen.monitors.len()));
                }
                words.push_str("Enter captures it.");
            }
        }
        if self.options.delay > 0 {
            words.push_str(&format!(" Captured {} seconds later.", self.options.delay));
        }
        words.push_str(" Tab for the toolbar, Escape cancels.");
        words
    }

    /// The hint under the toolbar.
    fn hint(&self) -> &'static str {
        match self.options.mode {
            Mode::Region if self.selection.is_some() => "Drag a new area, or move and size this one (arrows, Shift+arrows); Enter captures, Esc cancels",
            Mode::Region => "Drag to select an area, or click a window; arrow keys for the keyboard; Esc cancels",
            Mode::Window => "Click a window, or pick one with the arrow keys and press Enter; Esc cancels",
            Mode::Screen => "Click the screen or press Enter to capture it; Esc cancels",
        }
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub fn paint(&self, p: &mut Painter<'_>) {
        let s = self.scale;
        // The frozen screen, dimmed, and what is picked as it is.
        let target = &mut *p.surface;
        if (target.width, target.height) == (self.dimmed.width, self.dimmed.height) {
            target.pixels.copy_from_slice(&self.dimmed.pixels);
        }
        let lit = self.lit().map(|r| r.intersect(&self.frozen.image.bounds())).filter(|r| !r.is_empty());
        if let Some(r) = lit {
            let image = &self.frozen.image;
            if (target.width, target.height) == (image.width, image.height) {
                for y in r.top..r.bottom {
                    let row = (y * image.width) as usize;
                    target.pixels[row + r.left as usize..row + r.right as usize].copy_from_slice(&image.pixels[row + r.left as usize..row + r.right as usize]);
                }
            }
            outline(p, r, s);
            if self.options.mode == Mode::Region && !matches!(self.drag, Drag::Drawing { .. }) {
                for (x, y) in handles(r) {
                    let h = s.px(HANDLE);
                    let square = Rect::new(x - h, y - h, x + h + 1, y + h + 1);
                    p.fill(square, theme::accent());
                    p.outline(square, 0xFFFFFF);
                }
            }
            self.paint_label(p, r);
        }
        // The toolbar, and the hint under it.
        let (bar, items) = self.toolbar();
        theme::rounded_box(p, bar, s.px(8), theme::surface(), theme::border());
        for item in &items {
            let on = match item.id {
                Part::Mode(mode) => self.options.mode == mode,
                Part::Pointer => self.options.pointer,
                Part::Edit => self.options.edit,
                Part::Delay => self.options.delay > 0,
                Part::Close => false,
            };
            panel::face(p, item.rect, on, self.hot == Some(item.id), s);
            if item.id == Part::Close {
                super::banner::paint_close(p, item.rect, false, s);
                continue;
            }
            let label = self.label(item.id, &item.name);
            let w = panel::width(&label, false, TEXT, s);
            panel::text_in(p, item.rect, item.rect.left + (item.rect.width() - w) / 2, &label, if on { theme::on_accent() } else { theme::text() }, false, s);
        }
        if let Some(item) = self.focus.ring.then(|| self.focus.item(&items)).flatten() {
            panel::ring(p, item.rect, s);
        }
        let hint = self.hint();
        let w = panel::width(hint, false, TEXT, s) + s.px(20);
        let monitor = self.bar_monitor();
        let pill = Rect::sized(monitor.left + (monitor.width() - w) / 2, bar.bottom + s.px(6), w, s.px(24));
        theme::rounded_box(p, pill, s.px(12), theme::surface(), theme::border());
        panel::text_in(p, pill, pill.left + s.px(10), hint, theme::text_secondary(), false, s);
    }

    /// The size of what is picked ("640 × 480"), and a window's title, by
    /// its bottom right (inside it when there is no room outside).
    fn paint_label(&self, p: &mut Painter<'_>, r: Rect) {
        let s = self.scale;
        let mut text = format!("{} \u{d7} {}", r.width(), r.height());
        if self.options.mode == Mode::Window {
            if let Some(w) = self.window.and_then(|i| self.frozen.windows.get(i)).filter(|w| !w.title.is_empty()) {
                text = format!("{}  {text}", panel::fit(&w.title, s.px(300), false, TEXT, s));
            }
        }
        let w = panel::width(&text, false, TEXT, s) + s.px(12);
        let h = s.px(22);
        let b = self.frozen.bounds();
        let gap = s.px(6);
        let mut x = r.right - w;
        let mut y = r.bottom + gap;
        if y + h > b.bottom {
            y = r.bottom - h - gap;
            x = r.right - w - gap;
        }
        let x = x.clamp(b.left, (b.right - w).max(b.left));
        let y = y.clamp(b.top, (b.bottom - h).max(b.top));
        let label = Rect::sized(x, y, w, h);
        theme::rounded_box(p, label, s.px(4), theme::surface(), theme::border());
        panel::text_in(p, label, label.left + s.px(6), &text, theme::text(), false, s);
    }
}

/// The pointer for sizing by `edges`.
pub(super) fn edge_shape(edges: Edges) -> Shape {
    match (edges.left || edges.right, edges.top || edges.bottom) {
        (true, true) if (edges.left && edges.top) || (edges.right && edges.bottom) => Shape::SizeNwse,
        (true, true) => Shape::SizeNesw,
        (true, false) => Shape::SizeWe,
        _ => Shape::SizeNs,
    }
}

/// The eight handles of a region: its corners and the middles of its
/// edges.
pub fn handles(r: Rect) -> [(i32, i32); 8] {
    let (l, t, rr, b) = (r.left, r.top, r.right - 1, r.bottom - 1);
    let (mx, my) = ((l + rr) / 2, (t + b) / 2);
    [(l, t), (mx, t), (rr, t), (rr, my), (rr, b), (mx, b), (l, b), (l, my)]
}

/// A border round `r`, outside it: white with a dark line out of it, so it
/// shows on light and dark pictures alike.
fn outline(p: &mut Painter<'_>, r: Rect, s: Scale) {
    let width = s.px(1).max(1);
    for n in 1..=width {
        p.outline(Rect::new(r.left - n, r.top - n, r.right + n, r.bottom + n), 0xFFFFFF);
    }
    p.outline(Rect::new(r.left - width - 1, r.top - width - 1, r.right + width + 1, r.bottom + width + 1), 0x000000);
}

/// The countdown's pill (a delay running): where it is and what it says.
pub fn countdown(screen: Rect, seconds: u32, scale: Scale) -> (Rect, String) {
    let text = format!("Screenshot in {seconds}  \u{b7}  click here or press Print Screen to cancel");
    let w = panel::width(&text, false, TEXT, scale) + scale.px(24);
    (Rect::sized(screen.left + (screen.width() - w) / 2, screen.top + scale.px(BAR_TOP), w, scale.px(30)), text)
}

pub fn paint_countdown(p: &mut Painter<'_>, screen: Rect, seconds: u32, scale: Scale) {
    let (rect, text) = countdown(screen, seconds, scale);
    theme::rounded_box(p, rect, scale.px(15), theme::surface(), theme::accent());
    panel::text_in(p, rect, rect.left + scale.px(12), &text, theme::text(), false, scale);
}

/// A colour as the overlay dims it (half as bright).
pub fn dim(colour: Rgb) -> Rgb {
    (colour >> 1) & 0x7F7F7F
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    const W: i32 = 640;
    const H: i32 = 480;

    /// A 640x480 screen, each pixel a colour of its own, with two
    /// windows: a front one at (20,100) 60x40 and one behind at (50,130)
    /// 100x80; the pointer over the one behind.
    fn frozen() -> Frozen {
        let mut image = Surface::new(W, H, 32);
        for y in 0..H {
            for x in 0..W {
                image.pixels[(y * W + x) as usize] = ((x & 0xFF) as u32) << 16 | ((y & 0xFF) as u32) << 8 | ((x >> 8) << 4 | (y >> 8)) as u32;
            }
        }
        Frozen {
            image,
            pointer: (100, 180),
            shape: Shape::Arrow,
            windows: vec![Target { rect: Rect::sized(20, 100, 60, 40), title: "Front".into() }, Target { rect: Rect::sized(50, 130, 100, 80), title: "Behind".into() }],
            monitors: vec![Rect::sized(0, 0, W, H)],
            active: Some(1),
        }
    }

    fn session(options: Options) -> Session {
        Session::new(frozen(), options, None, Scale::NORMAL)
    }

    fn mods(shift: bool, ctrl: bool) -> Mods {
        Mods { shift, ctrl, ..Mods::default() }
    }

    fn shot(outcome: Outcome) -> Shot {
        match outcome {
            Outcome::Capture(shot) => shot,
            other => panic!("expected a capture, got {other:?}"),
        }
    }

    fn shot_of(outcome: Outcome) -> Rect {
        shot(outcome).rect
    }

    #[test]
    fn options_are_kept_as_text_and_read_back() {
        let options = Options { mode: Mode::Window, delay: 5, pointer: true, edit: true };
        assert_eq!(options.to_text(), "mode=window;delay=5;pointer=1;edit=1");
        // Kept before "then edit" was offered: off.
        assert_eq!(Options::parse("mode=window;delay=5;pointer=1"), Options { edit: false, ..options });
        assert_eq!(Options::parse(&options.to_text()), options);
        assert_eq!(Options::parse(""), Options::default());
        // A delay not offered, or a mode not known: the default.
        assert_eq!(Options::parse("mode=video;delay=7;pointer=0"), Options::default());
        let mut o = Options::default();
        let seen: Vec<u32> = (0..5)
            .map(|_| {
                o.delay = o.next_delay();
                o.delay
            })
            .collect();
        assert_eq!(seen, [3, 5, 10, 0, 3], "the delays round");
    }

    #[test]
    fn a_drag_draws_a_region_and_letting_go_captures_exactly_it() {
        let mut s = session(Options::default());
        assert_eq!(s.pointer_down(30, 140, true), Outcome::Redraw);
        s.pointer_move(60, 170);
        assert_eq!(s.selection, Some(Rect::new(30, 140, 61, 171)), "both points included");
        let taken = shot(s.pointer_up(60, 170));
        assert_eq!((taken.rect, taken.what.as_str(), taken.pointer), (Rect::new(30, 140, 61, 171), "Region", false));
        // Dragging up and to the left gives the same rectangle.
        let mut s = session(Options::default());
        s.pointer_down(60, 170, true);
        assert_eq!(shot_of(s.pointer_up(30, 140)), Rect::new(30, 140, 61, 171));
        // A drag past the screen's edge stops at it.
        let mut s = session(Options::default());
        s.pointer_down(630, 470, true);
        assert_eq!(shot_of(s.pointer_up(900, 900)), Rect::new(630, 470, 640, 480));
    }

    #[test]
    fn a_click_in_region_mode_takes_the_window_under_it_and_none_does_nothing() {
        let mut s = session(Options::default());
        s.pointer_down(70, 170, true);
        let taken = shot(s.pointer_up(71, 171));
        assert_eq!((taken.rect, taken.what.as_str()), (Rect::sized(50, 130, 100, 80), "Behind"));
        // The front one wins where they overlap.
        let mut s = session(Options::default());
        s.pointer_down(55, 135, true);
        assert_eq!(shot(s.pointer_up(55, 135)).what, "Front");
        // Over the desktop, a click picks nothing.
        let mut s = session(Options::default());
        s.pointer_down(5, 470, true);
        assert_eq!(s.pointer_up(5, 470), Outcome::Redraw);
        assert_eq!(s.selection, None);
    }

    #[test]
    fn the_last_region_is_offered_and_its_inside_and_handles_move_and_size_it() {
        let last = Rect::new(40, 140, 100, 190);
        let mut s = Session::new(frozen(), Options::default(), Some(last), Scale::NORMAL);
        assert_eq!(s.selection, Some(last));
        assert_eq!(s.cursor(70, 160), Shape::SizeAll);
        assert_eq!(s.cursor(40, 140), Shape::SizeNwse);
        assert_eq!(s.cursor(99, 160), Shape::SizeWe);
        assert_eq!(s.cursor(70, 189), Shape::SizeNs);
        assert_eq!(s.cursor(99, 140), Shape::SizeNesw);
        assert_eq!(s.cursor(5, 470), Shape::Cross);
        // Moving: kept to adjust (no capture), then Enter takes it.
        s.pointer_down(70, 160, true);
        s.pointer_move(80, 165);
        assert_eq!(s.pointer_up(80, 165), Outcome::Redraw);
        assert_eq!(s.selection, Some(Rect::new(50, 145, 110, 195)));
        // Sizing by the bottom-right corner.
        s.pointer_down(109, 194, true);
        assert_eq!(s.pointer_up(129, 204), Outcome::Redraw);
        assert_eq!(s.selection, Some(Rect::new(50, 145, 130, 205)));
        // Moved past the edge, it stays on the screen whole.
        s.pointer_down(60, 160, true);
        s.pointer_up(1000, 160);
        assert_eq!(s.selection, Some(Rect::new(560, 145, 640, 205)));
        assert_eq!(shot_of(s.key(Key::Enter, Mods::default())), Rect::new(560, 145, 640, 205));
        // A region no longer on the screen (it changed size) is not offered.
        let s = Session::new(frozen(), Options::default(), Some(Rect::new(700, 500, 800, 600)), Scale::NORMAL);
        assert_eq!(s.selection, None);
    }

    #[test]
    fn the_keyboard_makes_moves_and_sizes_a_region_to_the_pixel() {
        let mut s = session(Options::default());
        // The first arrow makes the middle half of the screen.
        assert_eq!(s.key(Key::Right, Mods::default()), Outcome::Redraw);
        assert_eq!(s.selection, Some(Rect::new(160, 120, 480, 360)));
        s.key(Key::Right, Mods::default());
        s.key(Key::Down, Mods::default());
        assert_eq!(s.selection, Some(Rect::new(161, 121, 481, 361)), "a pixel each");
        s.key(Key::Left, mods(false, true));
        assert_eq!(s.selection, Some(Rect::new(151, 121, 471, 361)), "ten with Ctrl");
        s.key(Key::Right, mods(true, false));
        s.key(Key::Up, mods(true, false));
        assert_eq!(s.selection, Some(Rect::new(151, 121, 472, 360)), "Shift sizes from the bottom right");
        // It never shrinks below a pixel, nor grows past the screen.
        for _ in 0..40 {
            s.key(Key::Left, mods(true, true));
        }
        assert_eq!(s.selection.unwrap().width(), 1);
        for _ in 0..60 {
            s.key(Key::Right, mods(true, true));
        }
        assert_eq!(s.selection.unwrap().right, 640);
        // Ctrl+A: the whole screen; Enter captures.
        s.key(Key::Char('a'), mods(false, true));
        assert_eq!(shot_of(s.key(Key::Enter, Mods::default())), Rect::new(0, 0, 640, 480));
        // Enter with no region makes one rather than capturing nothing.
        let mut s = session(Options::default());
        assert_eq!(s.key(Key::Enter, Mods::default()), Outcome::Redraw);
        assert!(s.selection.is_some());
        // At 200 %, Ctrl's step is twice as long.
        let mut s = Session::new(frozen(), Options::default(), Some(Rect::new(50, 150, 60, 160)), Scale(200));
        s.key(Key::Right, mods(false, true));
        assert_eq!(s.selection, Some(Rect::new(70, 150, 80, 160)));
    }

    #[test]
    fn window_mode_lights_the_window_under_the_pointer_and_the_keys_go_through_them() {
        let mut s = session(Options { mode: Mode::Window, ..Options::default() });
        // The pointer is over the one behind.
        assert_eq!(s.window, Some(1));
        assert_eq!(s.lit(), Some(Rect::sized(50, 130, 100, 80)));
        assert_eq!(s.pointer_move(30, 110), Outcome::Redraw);
        assert_eq!(s.window, Some(0));
        assert_eq!(s.pointer_move(31, 110), Outcome::Nothing, "the same window: nothing to draw");
        s.key(Key::Down, Mods::default());
        assert_eq!(s.window, Some(1));
        s.key(Key::Down, Mods::default());
        assert_eq!(s.window, Some(0), "round");
        let taken = shot(s.key(Key::Enter, Mods::default()));
        assert_eq!((taken.rect, taken.what.as_str()), (Rect::sized(20, 100, 60, 40), "Front"));
        // A click takes the window under it.
        let mut s = session(Options { mode: Mode::Window, ..Options::default() });
        assert_eq!(shot(s.pointer_down(140, 200, true)).what, "Behind");
        // A window partly off the screen is cut to it.
        let mut f = frozen();
        f.windows = vec![Target { rect: Rect::new(-10, 400, 700, 500), title: String::new() }];
        let mut s = Session::new(f, Options { mode: Mode::Window, ..Options::default() }, None, Scale::NORMAL);
        let taken = shot(s.key(Key::Enter, Mods::default()));
        assert_eq!((taken.rect, taken.what.as_str()), (Rect::new(0, 400, 640, 480), "Window"));
    }

    #[test]
    fn full_screen_takes_the_screen_under_the_pointer_of_several() {
        let mut f = frozen();
        f.monitors = vec![Rect::new(0, 0, 320, 480), Rect::new(320, 0, 640, 480)];
        let mut s = Session::new(f.clone(), Options { mode: Mode::Screen, ..Options::default() }, None, Scale::NORMAL);
        assert_eq!(s.monitor, 0, "the pointer is on the first");
        s.key(Key::Right, Mods::default());
        assert_eq!(shot_of(s.key(Key::Enter, Mods::default())), Rect::new(320, 0, 640, 480));
        let mut s = Session::new(f.clone(), Options { mode: Mode::Screen, ..Options::default() }, None, Scale::NORMAL);
        assert_eq!(shot_of(s.pointer_down(450, 300, true)), Rect::new(320, 0, 640, 480));
        // The toolbar is on the screen the pointer is on.
        let mut f2 = f;
        f2.pointer = (500, 300);
        let s = Session::new(f2, Options::default(), None, Scale::NORMAL);
        assert!(s.toolbar().0.left >= 320);
    }

    #[test]
    fn the_toolbar_picks_modes_delay_and_pointer_and_full_screen_with_one_screen_captures_at_once() {
        let mut s = session(Options::default());
        let (bar, items) = s.toolbar();
        assert_eq!(items.len(), 7);
        // Centred at the top, every part inside the bar.
        assert!((bar.left - (W - bar.right)).abs() <= 1, "{bar:?}");
        for item in &items {
            assert!(item.rect.left >= bar.left && item.rect.right <= bar.right && item.rect.top >= bar.top && item.rect.bottom <= bar.bottom);
        }
        let at = |id: Part| {
            let r = items.iter().find(|i| i.id == id).unwrap().rect;
            (r.left + r.width() / 2, r.top + r.height() / 2)
        };
        let (x, y) = at(Part::Mode(Mode::Window));
        s.pointer_move(x, y);
        assert_eq!(s.cursor(x, y), Shape::Arrow);
        s.pointer_down(x, y, true);
        assert_eq!(s.options.mode, Mode::Window);
        let (x, y) = at(Part::Delay);
        s.pointer_down(x, y, true);
        assert_eq!(s.options.delay, 3);
        let (x, y) = at(Part::Pointer);
        s.pointer_down(x, y, true);
        assert!(s.options.pointer);
        let (x, y) = at(Part::Mode(Mode::Screen));
        let taken = shot(s.pointer_down(x, y, true));
        assert_eq!((taken.rect, taken.pointer, taken.what.as_str()), (Rect::new(0, 0, W, H), true, "Full screen"));
        let (bar, items) = s.toolbar();
        let close = items.iter().find(|i| i.id == Part::Close).unwrap().rect;
        assert!(close.right <= bar.right);
        assert_eq!(s.pointer_down(close.left + 2, close.top + 2, true), Outcome::Cancel);
        // The right button cancels, as Esc does.
        assert_eq!(session(Options::default()).pointer_down(5, 470, false), Outcome::Cancel);
        assert_eq!(session(Options::default()).key(Key::Escape, Mods::default()), Outcome::Cancel);
    }

    #[test]
    fn tab_goes_through_the_toolbar_and_back_to_the_screen_and_letters_are_shortcuts() {
        let mut s = session(Options::default());
        let order: Vec<Option<Part>> = (0..8)
            .map(|_| {
                s.key(Key::Tab, Mods::default());
                s.focus.id
            })
            .collect();
        assert_eq!(
            order,
            [Some(Part::Mode(Mode::Region)), Some(Part::Mode(Mode::Window)), Some(Part::Mode(Mode::Screen)), Some(Part::Delay), Some(Part::Pointer), Some(Part::Edit), Some(Part::Close), None]
        );
        s.key(Key::Tab, mods(true, false));
        assert_eq!(s.focus.id, Some(Part::Close), "Shift+Tab from the screen: the last part");
        s.key(Key::Left, Mods::default());
        s.key(Key::Left, Mods::default());
        assert_eq!(s.focus.id, Some(Part::Pointer));
        s.key(Key::Enter, Mods::default());
        assert!(s.options.pointer);
        assert_eq!(s.spoken(), "Include pointer, toggle button, On");
        // Full screen from the toolbar's keys does not capture at once.
        s.focus.id = Some(Part::Mode(Mode::Screen));
        assert_eq!(s.key(Key::Char(' '), Mods::default()), Outcome::Redraw);
        assert_eq!(s.options.mode, Mode::Screen);
        // The letters, with the keyboard on the screen.
        let mut s = session(Options::default());
        s.key(Key::Char('w'), Mods::default());
        assert_eq!(s.options.mode, Mode::Window);
        s.key(Key::Char(' '), Mods::default());
        assert_eq!(s.options.mode, Mode::Region, "Space: region and window in turn");
        s.key(Key::Char('f'), Mods::default());
        assert_eq!(s.options.mode, Mode::Screen);
        s.key(Key::Char('d'), Mods::default());
        s.key(Key::Char('d'), Mods::default());
        assert_eq!(s.options.delay, 5);
        s.key(Key::Char('p'), Mods::default());
        assert!(s.options.pointer);
        // E: open the picture in the markup window once taken (#615).
        s.key(Key::Char('e'), Mods::default());
        assert!(s.options.edit);
        assert_eq!(s.key(Key::Escape, Mods::default()), Outcome::Cancel);
    }

    #[test]
    fn a_screen_reader_hears_what_is_picked_and_the_keys() {
        let mut s = session(Options::default());
        assert_eq!(s.spoken(), "Screen capture, region. Drag to select an area, or press an arrow key for one to move with the keys. Tab for the toolbar, Escape cancels.");
        s.selection = Some(Rect::new(10, 20, 50, 50));
        assert_eq!(
            s.spoken(),
            "Screen capture, region. Selected 40 by 30 pixels at 10, 20. Enter captures it, the arrow keys move it, Shift and the arrow keys size it. Tab for the toolbar, Escape cancels."
        );
        s.key(Key::Char('w'), Mods::default());
        s.options.delay = 3;
        assert_eq!(s.spoken(), "Screen capture, window. Behind, window 2 of 2. Enter captures it, the arrow keys pick another. Captured 3 seconds later. Tab for the toolbar, Escape cancels.");
        s.key(Key::Tab, Mods::default());
        assert_eq!(s.spoken(), "Region, toggle button, Off");
    }

    #[test]
    fn a_screenshot_on_the_clipboard_is_announced_to_the_programs_watching_it() {
        // #614: a program's clipboard listener hears of a screenshot as of
        // another program's copy; a window gone stops listening.
        use crate::win32::clipboard::{SystemClipboard, WM_CLIPBOARDUPDATE};
        use crate::win32::kobj;
        let (pid, gone) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
        let listener = kobj::window_slot(pid) << kobj::HWND_SLOT_SHIFT | 0x1000;
        let stale = kobj::window_slot(gone) << kobj::HWND_SLOT_SHIFT | 0x1000;
        kobj::with(|k| k.add_window(listener, pid));
        let clipboard = SystemClipboard::default();
        clipboard.with(|s| s.listeners = vec![listener, stale]);
        let mut image = Surface::new(4, 3, 32);
        image.pixels.fill(0x00FF00);
        let sequence = copy_picture(&clipboard, &image, &png_file(&image));
        assert_eq!(clipboard.with(|s| (s.sequence, s.notified, s.changed_by, s.owner, s.entries.len())), (sequence, sequence, 0, 0, 2));
        let heard: Vec<(u32, u32)> = kobj::with(|k| k.inbox.get(&pid).map(|q| q.iter().map(|m| (m.hwnd, m.message)).collect()).unwrap_or_default());
        assert_eq!(heard, vec![(listener, WM_CLIPBOARDUPDATE)]);
        assert_eq!(clipboard.with(|s| s.listeners.clone()), vec![listener]);
        kobj::with(|k| {
            k.inbox.remove(&pid);
            k.end(pid, 0);
            k.end(gone, 0);
        });
    }

    #[test]
    fn the_picture_is_the_screens_own_pixels_and_the_pointer_goes_in_when_asked() {
        let f = frozen();
        let rect = Rect::new(30, 140, 61, 171);
        let image = picture(&f, &Shot { rect, what: String::new(), pointer: false }).unwrap();
        assert_eq!((image.width, image.height), (31, 31));
        for y in 0..31 {
            for x in 0..31 {
                assert_eq!(image.pixels[(y * 31 + x) as usize], f.image.pixels[((140 + y) * W + 30 + x) as usize]);
            }
        }
        // With the pointer: its hot spot where it was on the screen.
        let mut f = frozen();
        f.pointer = (40, 150);
        let with = picture(&f, &Shot { rect, what: String::new(), pointer: true }).unwrap();
        let mut expected = image.clone();
        Shape::Arrow.draw((10, 10), |x, y, c| {
            if x >= 0 && y >= 0 && x < 31 && y < 31 {
                expected.pixels[(y * 31 + x) as usize] = c;
            }
        });
        assert_ne!(with.pixels, image.pixels);
        assert_eq!(with.pixels, expected.pixels);
        // Off the screen: nothing.
        assert!(picture(&f, &Shot { rect: Rect::new(700, 500, 800, 600), what: String::new(), pointer: false }).is_none());
    }

    #[test]
    fn files_png_bmp_and_the_clipboards_dib_hold_the_same_pixels() {
        let f = frozen();
        let image = picture(&f, &Shot { rect: Rect::new(250, 5, 287, 22), what: String::new(), pointer: false }).unwrap();
        let png = png_file(&image);
        assert_eq!(from_png(&png).unwrap().pixels, image.pixels);
        let bmp = bmp_file(&image);
        assert_eq!(&bmp[..2], b"BM");
        assert_eq!(u32::from_le_bytes(bmp[2..6].try_into().unwrap()) as usize, bmp.len());
        assert_eq!(u32::from_le_bytes(bmp[10..14].try_into().unwrap()), 54, "the pixels after the headers");
        let back = crate::win32::clipboard::dib_to_surface(&bmp[14..]).unwrap();
        assert_eq!((back.width, back.height), (37, 17));
        assert_eq!(back.pixels, image.pixels);
    }

    #[test]
    fn thumbnails_keep_the_shape_and_never_grow() {
        let mut image = Surface::new(400, 100, 32);
        for (i, p) in image.pixels.iter_mut().enumerate() {
            *p = if (i % 400) < 200 { 0xFF0000 } else { 0x0000FF };
        }
        let t = thumbnail(&image, (120, 120));
        assert_eq!((t.width, t.height), (120, 30));
        assert_eq!(t.pixels[0], Some(0xFF0000));
        assert_eq!(t.pixels[119], Some(0x0000FF));
        let tall = thumbnail(&Surface::new(50, 500, 32), (300, 100));
        assert_eq!((tall.width, tall.height), (10, 100));
        let small = thumbnail(&Surface::new(20, 10, 32), (300, 100));
        assert_eq!((small.width, small.height), (20, 10), "a small picture as it is");
    }

    #[test]
    fn files_are_named_by_the_time_as_snipping_tool_names_them() {
        assert_eq!(file_stem(2026, 12, 7, 9, 5, 3), "Screenshot 2026-12-07 090503");
    }

    #[test]
    fn the_overlay_dims_all_but_what_is_picked_and_the_toolbar_scales() {
        let mut s = Session::new(frozen(), Options::default(), Some(Rect::new(100, 180, 150, 220)), Scale::NORMAL);
        let mut target = Surface::new(W, H, 32);
        s.paint(&mut Painter { clip: crate::win32::gfx::Region::from_rect(target.bounds()), surface: &mut target, ox: 0, oy: 0, mirror: None, zoom: Default::default() });
        let at = |t: &Surface, x: i32, y: i32| t.pixels[(y * W + x) as usize];
        let frozen = &s.frozen.image;
        assert_eq!(at(&target, 120, 200), frozen.pixels[(200 * W + 120) as usize], "inside: as it is");
        assert_eq!(at(&target, 10, 470), dim(frozen.pixels[(470 * W + 10) as usize]), "outside: dimmed");
        assert_eq!(at(&target, 99, 188), 0xFFFFFF, "a white border just outside");
        assert_eq!(at(&target, 98, 188), 0x000000, "and a dark one out of it");
        // At 200 % the toolbar is twice as tall.
        let (bar, _) = s.toolbar();
        s.scale = Scale(200);
        let (big, _) = s.toolbar();
        assert_eq!(big.height(), 2 * bar.height());
    }

    #[test]
    fn the_countdown_says_how_long_and_how_to_cancel() {
        let (rect, text) = countdown(Rect::sized(0, 0, 1024, 768), 3, Scale::NORMAL);
        assert_eq!(text, "Screenshot in 3  \u{b7}  click here or press Print Screen to cancel");
        assert!((rect.left - (1024 - rect.right)).abs() <= 1);
    }
}
