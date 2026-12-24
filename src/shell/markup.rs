//! Markup for a screenshot (#615): crop, pen, highlighter, arrow,
//! rectangle, oval, text, blur and an eraser (#631), with undo and zoom,
//! in a small window of the shell; then copy or save. Opened from a
//! screenshot's notice ("Edit"), right after a capture (the overlay's
//! "Then edit") or from the picture viewer (E).
//!
//! - **Text** is typed where the picture is clicked (or at a spot the
//!   arrows move, then Enter): every key is the text's while it is typed,
//!   Shift+Enter starts a line, Enter puts it in, Esc drops it. Then it
//!   moves like a shape and takes a colour (1-6) and a size ([ and ]).
//! - **The eraser** takes out a whole mark (Snipping Tool's), as undo
//!   would but anywhere in the history: the picture is drawn again
//!   without it, and undo puts it back. With the keys, the arrows pick
//!   a mark and Enter or Delete takes it out.
//! - **Zoom** (`zoom`): Ctrl+plus, Ctrl+minus, Ctrl+wheel at the pointer,
//!   Ctrl+0 fits; zoomed in, the wheel scrolls and the view follows what
//!   the keys draw.
//!
//! What it takes from Windows' Snipping Tool and from macOS's markup, and
//! why (docs/screenshots-tool.md has the whole of it):
//! - **The tools stay put** (Snipping Tool): a tool is picked once and
//!   draws until another is picked; each keeps its own colour and width
//!   (a red pen and a yellow highlighter), kept for next time.
//! - **The last shape stays adjustable** (macOS): an arrow, a rectangle or
//!   a blur just drawn keeps its handles; dragging them, or the arrow
//!   keys, changes it, and a colour or width picked changes it too. It is
//!   in the picture at once (copied and saved as it is shown); drawing
//!   anything else lets it go.
//! - **Shift constrains** (both): a straight pen line, an arrow at 45°, a
//!   square.
//! - **Crop has handles and is applied** (Snipping Tool): Enter, the
//!   Apply button or another tool applies it; Esc puts it back.
//! - **The highlighter goes under the text:** it multiplies, so black
//!   text stays black and only the paper turns yellow, and one stroke
//!   over itself does not darken.
//! - **Blur destroys:** neither does it well (Snipping Tool has none,
//!   macOS none either). Here a part is pixelated in large blocks, each
//!   the average of its pixels, coarsened further, so that nothing of
//!   what was under it is in the picture; or it is blacked out (B again).
//!   The original pixels are kept only in memory, for undo, and never
//!   reach the clipboard or the file.
//! - **The keyboard alone does everything,** with the keys shown by each
//!   button and in the hint under the picture: the tools by letter, 1-6
//!   the colours, [ and ] the width, the arrows draw (the pen) or move
//!   (a shape, the crop), Shift+arrows size from the end, Alt+arrows
//!   from the start, Enter puts the pen down and up, keeps a shape,
//!   applies the crop. Ctrl+Z, Ctrl+Y, Ctrl+C, Ctrl+S, Ctrl+Shift+S; Esc
//!   closes, asking first when there are changes. A screen reader hears
//!   every part and what is on the picture ([`Editor::spoken`]).
//! - **At the user's scale:** the window, its buttons and handles, the
//!   widths and the keyboard's steps; the picture is edited at its own
//!   pixels and shown smaller (never larger) to fit.
//!
//! Pure: the editor is a function of the picture and the input; the
//! shell keeps the files and the clipboard (`screenshots`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::capture::Edges;
use super::panel::{self, Focus, Item, Role, Scale, TEXT};
use super::zoom::{self, Zoom};
use super::{Key, Mods};
use crate::win32::cursor::Shape;
use crate::win32::gfx::{Rect, Rgb, Surface};
use crate::win32::theme;
use crate::win32::user::Painter;

// ── Tools and their styles ───────────────────────────────────────────────

/// What a drag (or the keyboard) does on the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Crop,
    Pen,
    Highlighter,
    Arrow,
    Rectangle,
    Oval,
    Text,
    Blur,
    Eraser,
}

impl Tool {
    pub const ALL: [Tool; 9] = [Tool::Crop, Tool::Pen, Tool::Highlighter, Tool::Arrow, Tool::Rectangle, Tool::Oval, Tool::Text, Tool::Blur, Tool::Eraser];

    pub fn name(self) -> &'static str {
        match self {
            Self::Crop => "Crop",
            Self::Pen => "Pen",
            Self::Highlighter => "Highlighter",
            Self::Arrow => "Arrow",
            Self::Rectangle => "Rectangle",
            Self::Oval => "Oval",
            Self::Text => "Text",
            Self::Blur => "Blur",
            Self::Eraser => "Eraser",
        }
    }

    /// Its key.
    pub fn letter(self) -> char {
        match self {
            Self::Crop => 'C',
            Self::Pen => 'P',
            Self::Highlighter => 'H',
            Self::Arrow => 'A',
            Self::Rectangle => 'R',
            Self::Oval => 'O',
            Self::Text => 'T',
            Self::Blur => 'B',
            Self::Eraser => 'E',
        }
    }

    fn of_letter(c: char) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.letter() == c.to_ascii_uppercase())
    }

    fn key(self) -> &'static str {
        match self {
            Self::Crop => "crop",
            Self::Pen => "pen",
            Self::Highlighter => "highlighter",
            Self::Arrow => "arrow",
            Self::Rectangle => "rectangle",
            Self::Oval => "oval",
            Self::Text => "text",
            Self::Blur => "blur",
            Self::Eraser => "eraser",
        }
    }

    /// Its colour and width, kept apart from the other tools'.
    fn style_index(self) -> Option<usize> {
        match self {
            Self::Pen => Some(0),
            Self::Highlighter => Some(1),
            Self::Arrow => Some(2),
            Self::Rectangle => Some(3),
            Self::Oval => Some(4),
            Self::Text => Some(5),
            _ => None,
        }
    }

    /// The widths [ and ] step through: the text's sizes, or the lines'.
    fn widths(self) -> &'static [i32; 6] {
        if self == Self::Text {
            &TEXT_SIZES
        } else {
            &WIDTHS
        }
    }

    /// The tools with a colour and a width, in [`Prefs::styles`]' order.
    const STYLED: [Tool; 6] = [Tool::Pen, Tool::Highlighter, Tool::Arrow, Tool::Rectangle, Tool::Oval, Tool::Text];
}

/// The colours offered, with their names (keys 1 to 6).
pub const COLOURS: [(Rgb, &str); 6] = [(0xE53935, "Red"), (0xFFD600, "Yellow"), (0x43A047, "Green"), (0x1E88E5, "Blue"), (0x000000, "Black"), (0xFFFFFF, "White")];
/// The widths offered, in pixels at 100 % ([ and ] step through them).
pub const WIDTHS: [i32; 6] = [1, 2, 4, 8, 16, 32];
/// The text's sizes (its line's height), in pixels at 100 %: the heights
/// the shell's faces come in, so a label is never a blurred scaling.
pub const TEXT_SIZES: [i32; 6] = [13, 16, 20, 32, 40, 52];

/// A tool's colour (an index of [`COLOURS`]) and width (one of
/// [`WIDTHS`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    pub colour: usize,
    pub width: i32,
}

impl Style {
    pub fn rgb(self) -> Rgb {
        COLOURS[self.colour.min(COLOURS.len() - 1)].0
    }
}

/// The user's choices, kept for next time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prefs {
    pub tool: Tool,
    /// The pen's, the highlighter's, the arrow's, the rectangle's, the
    /// oval's and the text's (its width is its size).
    pub styles: [Style; 6],
    /// Blur blacks out rather than pixelates.
    pub solid: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        let red = |width| Style { colour: 0, width };
        Self { tool: Tool::Pen, styles: [red(4), Style { colour: 1, width: 16 }, red(4), red(4), red(4), red(20)], solid: false }
    }
}

impl Prefs {
    /// As kept in the registry: `tool=pen;pen=0/4;highlighter=1/16;...`.
    pub fn to_text(self) -> String {
        let mut out = format!("tool={}", if self.tool == Tool::Crop { Tool::Pen.key() } else { self.tool.key() });
        for tool in Tool::STYLED {
            let style = self.styles[tool.style_index().expect("styled")];
            out.push_str(&format!(";{}={}/{}", tool.key(), style.colour, style.width));
        }
        out.push_str(if self.solid { ";blur=solid" } else { ";blur=pixelate" });
        out
    }

    /// From [`Prefs::to_text`]'s text; what is missing or wrong is the
    /// default.
    pub fn parse(text: &str) -> Self {
        let mut prefs = Self::default();
        for pair in text.split(';') {
            let Some((name, value)) = pair.split_once('=') else { continue };
            let (name, value) = (name.trim(), value.trim());
            if name == "tool" {
                prefs.tool = Tool::ALL.into_iter().find(|t| t.key() == value && *t != Tool::Crop).unwrap_or(prefs.tool);
            } else if name == "blur" {
                prefs.solid = value == "solid";
            } else if let Some(tool) = Tool::ALL.into_iter().find(|t| t.key() == name && t.style_index().is_some()) {
                let Some((colour, width)) = value.split_once('/') else { continue };
                if let (Ok(colour), Ok(width)) = (colour.parse::<usize>(), width.parse::<i32>()) {
                    if colour < COLOURS.len() && tool.widths().contains(&width) {
                        prefs.styles[tool.style_index().expect("styled")] = Style { colour, width };
                    }
                }
            }
        }
        prefs
    }
}

// ── Marks, and how they change the picture ───────────────────────────────

/// A point of the picture, in its pixels.
pub type Point = (i32, i32);

/// A change to the picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mark {
    /// The pen's (or the highlighter's, which multiplies) line through
    /// `points`, `width` pixels wide.
    Stroke { points: Vec<Point>, colour: Rgb, width: i32, highlight: bool },
    Arrow { from: Point, to: Point, colour: Rgb, width: i32 },
    /// An outline `width` pixels wide, inside `rect`.
    Rectangle { rect: Rect, colour: Rgb, width: i32 },
    /// An ellipse's outline `width` pixels wide, inside `rect`.
    Oval { rect: Rect, colour: Rgb, width: i32 },
    /// `text` (lines split at `\n`) with its top left at `at`, its lines
    /// `size` pixels tall.
    Text { at: Point, text: String, colour: Rgb, size: i32 },
    /// `rect` pixelated in blocks of `block` pixels, or blacked out.
    Blur { rect: Rect, solid: bool, block: i32 },
    /// The picture cut to `rect`.
    Crop(Rect),
    /// The mark numbered `id` taken out (the eraser): undo puts it back.
    Erase { id: u32 },
}

impl Mark {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Stroke { highlight: false, .. } => "pen line",
            Self::Stroke { highlight: true, .. } => "highlight",
            Self::Arrow { .. } => "arrow",
            Self::Rectangle { .. } => "rectangle",
            Self::Oval { .. } => "oval",
            Self::Text { .. } => "text",
            Self::Blur { .. } => "blur",
            Self::Crop(_) => "crop",
            Self::Erase { .. } => "erase",
        }
    }

    /// Make the change on `image`.
    pub fn apply(&self, image: &mut Surface) {
        match self {
            Self::Stroke { points, colour, width, highlight } => {
                let mut mask = Mask::new(image.bounds());
                let path = smooth(points);
                let r = *width as f32 / 2.0;
                if path.len() == 1 {
                    mask.segment(path[0], path[0], r);
                }
                for pair in path.windows(2) {
                    mask.segment(pair[0], pair[1], r);
                }
                mask.paint(image, *colour, *highlight);
            }
            Self::Arrow { from, to, colour, width } => {
                let mut mask = Mask::new(image.bounds());
                arrow(&mut mask, *from, *to, *width);
                mask.paint(image, *colour, false);
            }
            Self::Rectangle { rect, colour, width } => {
                let rect = rect.intersect(&image.bounds());
                let inner = rect.inflate(-width, -width);
                for y in rect.top..rect.bottom {
                    for x in rect.left..rect.right {
                        if !inner.contains(x, y) {
                            image.pixels[(y * image.width + x) as usize] = *colour;
                        }
                    }
                }
            }
            Self::Oval { rect, colour, width } => {
                let mut mask = Mask::new(image.bounds());
                mask.oval(*rect, *width);
                mask.paint(image, *colour, false);
            }
            Self::Text { at, text, colour, size } => {
                use super::glyphs::Draw;
                let clip = crate::win32::gfx::Region::from_rect(image.bounds());
                let line = crate::win32::user::face_height(*size, false);
                let mut p = Painter { surface: image, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
                for (i, text) in text.split('\n').enumerate() {
                    p.utext_sized(at.0, at.1 + i as i32 * line, text, *colour, false, *size);
                }
            }
            Self::Blur { rect, solid, block } => {
                if *solid {
                    fill(image, *rect, 0x000000);
                } else {
                    pixelate(image, *rect, *block);
                }
            }
            Self::Crop(rect) => {
                let rect = rect.intersect(&image.bounds());
                if rect.is_empty() {
                    return;
                }
                let mut out = Surface::new(rect.width(), rect.height(), 32);
                for y in 0..rect.height() {
                    let from = ((rect.top + y) * image.width + rect.left) as usize;
                    let to = (y * rect.width()) as usize;
                    out.pixels[to..to + rect.width() as usize].copy_from_slice(&image.pixels[from..from + rect.width() as usize]);
                }
                *image = out;
            }
            // (The picture is drawn again without the mark.)
            Self::Erase { .. } => {}
        }
    }

    /// Its shape, when it can be adjusted (an arrow, a rectangle, an
    /// oval, a text, a blur).
    fn geometry(&self) -> Option<Geometry> {
        match self {
            Self::Arrow { from, to, .. } => Some(Geometry::Line(*from, *to)),
            Self::Rectangle { rect, .. } | Self::Oval { rect, .. } | Self::Blur { rect, .. } => Some(Geometry::Box(*rect)),
            Self::Text { .. } => Some(Geometry::Box(self.bounds())),
            _ => None,
        }
    }

    fn with_geometry(&self, g: Geometry) -> Self {
        match (self.clone(), g) {
            (Self::Arrow { colour, width, .. }, Geometry::Line(from, to)) => Self::Arrow { from, to, colour, width },
            (Self::Rectangle { colour, width, .. }, Geometry::Box(rect)) => Self::Rectangle { rect, colour, width },
            (Self::Oval { colour, width, .. }, Geometry::Box(rect)) => Self::Oval { rect, colour, width },
            // A text moves (it is as large as its letters).
            (Self::Text { text, colour, size, .. }, Geometry::Box(rect)) => Self::Text { at: (rect.left, rect.top), text, colour, size },
            (Self::Blur { solid, block, .. }, Geometry::Box(rect)) => Self::Blur { rect, solid, block },
            (mark, _) => mark,
        }
    }

    /// Whether it draws anything (the eraser can take it out).
    fn drawn(&self) -> bool {
        !matches!(self, Self::Crop(_) | Self::Erase { .. })
    }

    /// The box round what it draws, in the picture's pixels then.
    pub fn bounds(&self) -> Rect {
        match self {
            Self::Stroke { points, width, .. } => {
                let r = (*width + 1) / 2 + 1;
                let (mut l, mut t, mut rr, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
                for p in points {
                    (l, t, rr, b) = (l.min(p.0), t.min(p.1), rr.max(p.0), b.max(p.1));
                }
                if points.is_empty() {
                    return Rect::default();
                }
                Rect::new(l - r, t - r, rr + 1 + r, b + 1 + r)
            }
            Self::Arrow { from, to, width, .. } => {
                let r = *width * 2 + 6;
                Rect::new(from.0.min(to.0) - r, from.1.min(to.1) - r, from.0.max(to.0) + 1 + r, from.1.max(to.1) + 1 + r)
            }
            Self::Rectangle { rect, .. } | Self::Oval { rect, .. } | Self::Blur { rect, .. } | Self::Crop(rect) => *rect,
            Self::Text { at, text, size, .. } => {
                let (w, h) = text_size(text, *size);
                Rect::sized(at.0, at.1, w, h)
            }
            Self::Erase { .. } => Rect::default(),
        }
    }

    /// Whether `p` (in its pixels) is on what it draws, `slack` pixels
    /// away at most: a line's or an outline's ink, a text's or a blur's
    /// box.
    pub fn hits(&self, p: Point, slack: i32) -> bool {
        let (px, py) = (p.0 as f32 + 0.5, p.1 as f32 + 0.5);
        let near_segment = |a: Point, b: Point, reach: f32| {
            let (a, b) = ((a.0 as f32 + 0.5, a.1 as f32 + 0.5), (b.0 as f32 + 0.5, b.1 as f32 + 0.5));
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let length2 = dx * dx + dy * dy;
            let t = if length2 > 0.0 { (((px - a.0) * dx + (py - a.1) * dy) / length2).clamp(0.0, 1.0) } else { 0.0 };
            let (cx, cy) = (a.0 + t * dx - px, a.1 + t * dy - py);
            (cx * cx + cy * cy).sqrt() <= reach
        };
        let slack_f = slack as f32;
        match self {
            Self::Stroke { points, width, .. } => {
                let reach = *width as f32 / 2.0 + slack_f;
                match points.as_slice() {
                    [] => false,
                    [one] => near_segment(*one, *one, reach),
                    many => many.windows(2).any(|w| near_segment(w[0], w[1], reach)),
                }
            }
            Self::Arrow { from, to, width, .. } => near_segment(*from, *to, *width as f32 * 1.5 + 3.0 + slack_f),
            Self::Rectangle { rect, width, .. } => rect.inflate(slack, slack).contains(p.0, p.1) && !rect.inflate(-width - slack, -width - slack).contains(p.0, p.1),
            Self::Oval { rect, width, .. } => {
                let d = oval_distance(*rect, px, py);
                d <= slack_f + 0.5 && d >= -(*width as f32) - slack_f - 0.5
            }
            Self::Text { .. } | Self::Blur { .. } => self.bounds().inflate(slack, slack).contains(p.0, p.1),
            Self::Crop(_) | Self::Erase { .. } => false,
        }
    }
}

/// How large `text` is at `size`: its widest line, and its lines' height.
pub fn text_size(text: &str, size: i32) -> (i32, i32) {
    let line = crate::win32::user::face_height(size, false);
    let lines: Vec<&str> = text.split('\n').collect();
    let width = lines.iter().map(|l| super::glyphs::width_sized(l, false, size)).max().unwrap_or(0);
    (width.max(1), line * lines.len() as i32)
}

/// How far (in pixels, about) the point (`px`, `py`) is outside the
/// ellipse in `rect` (negative: inside): the ellipse's equation over its
/// gradient, which is the distance near the curve.
fn oval_distance(rect: Rect, px: f32, py: f32) -> f32 {
    let (a, b) = (rect.width() as f32 / 2.0, rect.height() as f32 / 2.0);
    let (cx, cy) = (rect.left as f32 + a, rect.top as f32 + b);
    if a <= 0.0 || b <= 0.0 {
        return f32::MAX;
    }
    let (x, y) = (px - cx, py - cy);
    let f = x * x / (a * a) + y * y / (b * b) - 1.0;
    let (gx, gy) = (2.0 * x / (a * a), 2.0 * y / (b * b));
    let g = (gx * gx + gy * gy).sqrt();
    if g < 1e-6 {
        // Its middle: as deep inside as its smaller half-axis.
        return -a.min(b);
    }
    f / g
}

/// `rect` of `image` filled with `colour`.
fn fill(image: &mut Surface, rect: Rect, colour: Rgb) {
    let rect = rect.intersect(&image.bounds());
    if rect.is_empty() {
        return;
    }
    for y in rect.top..rect.bottom {
        let row = (y * image.width) as usize;
        image.pixels[row + rect.left as usize..row + rect.right as usize].fill(colour);
    }
}

/// `rect` of `image` in blocks of `block` pixels from its top left, each
/// the average of its pixels with each channel rounded to a multiple of
/// 32: every pixel of a block is the same, so nothing finer than the
/// block is left, and the rounding takes away most of what the averages
/// could still say (Depix-style matching of a known font's blocks needs
/// the exact averages).
pub fn pixelate(image: &mut Surface, rect: Rect, block: i32) {
    let rect = rect.intersect(&image.bounds());
    let block = block.max(1);
    let mut y = rect.top;
    while y < rect.bottom {
        let y1 = (y + block).min(rect.bottom);
        let mut x = rect.left;
        while x < rect.right {
            let x1 = (x + block).min(rect.right);
            let (mut r, mut g, mut b) = (0u64, 0u64, 0u64);
            for yy in y..y1 {
                for xx in x..x1 {
                    let p = image.pixels[(yy * image.width + xx) as usize];
                    r += (p >> 16 & 0xFF) as u64;
                    g += (p >> 8 & 0xFF) as u64;
                    b += (p & 0xFF) as u64;
                }
            }
            let n = ((y1 - y) * (x1 - x)) as u64;
            let coarse = |v: u64| (((v / n + 16) / 32 * 32).min(255)) as u32;
            fill(image, Rect::new(x, y, x1, y1), coarse(r) << 16 | coarse(g) << 8 | coarse(b));
            x = x1;
        }
        y = y1;
    }
}

/// How much of each pixel a shape covers (0 to 255), so that a shape is
/// drawn once however its parts overlap (a highlighter crossing itself
/// does not darken) and its edges are smooth.
struct Mask {
    rect: Rect,
    cover: Vec<u8>,
}

impl Mask {
    fn new(rect: Rect) -> Self {
        Self { rect, cover: vec![0; (rect.width().max(0) * rect.height().max(0)) as usize] }
    }

    fn put(&mut self, x: i32, y: i32, cover: f32) {
        if cover <= 0.0 || !self.rect.contains(x, y) {
            return;
        }
        let at = ((y - self.rect.top) * self.rect.width() + x - self.rect.left) as usize;
        let c = (cover.min(1.0) * 255.0 + 0.5) as u8;
        self.cover[at] = self.cover[at].max(c);
    }

    /// A line from `a` to `b` (pixel coordinates; a pixel's middle is at
    /// +0.5) with round ends, `r` from its middle to its edge.
    fn segment(&mut self, a: (f32, f32), b: (f32, f32), r: f32) {
        let r = r.max(0.5);
        let (left, right) = ((a.0.min(b.0) - r - 1.0) as i32, (a.0.max(b.0) + r + 1.0) as i32 + 1);
        let (top, bottom) = ((a.1.min(b.1) - r - 1.0) as i32, (a.1.max(b.1) + r + 1.0) as i32 + 1);
        let area = Rect::new(left, top, right, bottom).intersect(&self.rect);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length2 = dx * dx + dy * dy;
        for y in area.top..area.bottom {
            for x in area.left..area.right {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let t = if length2 > 0.0 { (((px - a.0) * dx + (py - a.1) * dy) / length2).clamp(0.0, 1.0) } else { 0.0 };
                let (cx, cy) = (a.0 + t * dx - px, a.1 + t * dy - py);
                let d = (cx * cx + cy * cy).sqrt();
                self.put(x, y, r + 0.5 - d);
            }
        }
    }

    /// An ellipse's outline inside `rect`, `width` pixels wide (filled
    /// when the width reaches its middle), its edges smooth.
    fn oval(&mut self, rect: Rect, width: i32) {
        let area = rect.intersect(&self.rect);
        let (a, b) = (rect.width() as f32 / 2.0, rect.height() as f32 / 2.0);
        if area.is_empty() || a <= 0.0 || b <= 0.0 {
            return;
        }
        let w = width.max(1) as f32;
        let hollow = a > w && b > w;
        let inner = Rect::new(rect.left + width, rect.top + width, rect.right - width, rect.bottom - width);
        for y in area.top..area.bottom {
            for x in area.left..area.right {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let outside = (0.5 - oval_distance(rect, px, py)).clamp(0.0, 1.0);
                let cover = if hollow { outside * (0.5 + oval_distance(inner, px, py)).clamp(0.0, 1.0) } else { outside };
                self.put(x, y, cover);
            }
        }
    }

    /// A filled triangle.
    fn triangle(&mut self, p: [(f32, f32); 3]) {
        let area = Rect::new(
            p.iter().map(|q| q.0).fold(f32::MAX, f32::min) as i32 - 1,
            p.iter().map(|q| q.1).fold(f32::MAX, f32::min) as i32 - 1,
            p.iter().map(|q| q.0).fold(f32::MIN, f32::max) as i32 + 2,
            p.iter().map(|q| q.1).fold(f32::MIN, f32::max) as i32 + 2,
        )
        .intersect(&self.rect);
        // Wound one way: the inside is on the same side of every edge.
        let twice = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[1].1 - p[0].1) * (p[2].0 - p[0].0);
        if twice.abs() < 0.01 {
            return;
        }
        let sign = twice.signum();
        for y in area.top..area.bottom {
            for x in area.left..area.right {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let mut inside = f32::MAX;
                for i in 0..3 {
                    let (a, b) = (p[i], p[(i + 1) % 3]);
                    let (ex, ey) = (b.0 - a.0, b.1 - a.1);
                    let length = (ex * ex + ey * ey).sqrt().max(0.001);
                    let d = sign * (ex * (py - a.1) - ey * (px - a.0)) / length;
                    inside = inside.min(d);
                }
                self.put(x, y, inside + 0.5);
            }
        }
    }

    /// Draw `colour` where the mask covers: over the picture, or (the
    /// highlighter) multiplied with it, so dark text stays dark.
    fn paint(&self, image: &mut Surface, colour: Rgb, multiply: bool) {
        let rect = self.rect.intersect(&image.bounds());
        for y in rect.top..rect.bottom {
            for x in rect.left..rect.right {
                let c = self.cover[((y - self.rect.top) * self.rect.width() + x - self.rect.left) as usize] as u32;
                if c == 0 {
                    continue;
                }
                let at = (y * image.width + x) as usize;
                let under = image.pixels[at];
                let over = if multiply { multiply_rgb(under, colour) } else { colour };
                image.pixels[at] = mix(under, over, c);
            }
        }
    }
}

/// Each channel of `a` times that of `b` (white leaves `a` as it is).
pub fn multiply_rgb(a: Rgb, b: Rgb) -> Rgb {
    let ch = |shift: u32| ((a >> shift & 0xFF) * (b >> shift & 0xFF) + 127) / 255;
    ch(16) << 16 | ch(8) << 8 | ch(0)
}

/// `over` on `under`, `cover` of 255 of it.
fn mix(under: Rgb, over: Rgb, cover: u32) -> Rgb {
    if cover >= 255 {
        return over;
    }
    let ch = |shift: u32| ((under >> shift & 0xFF) * (255 - cover) + (over >> shift & 0xFF) * cover + 127) / 255;
    ch(16) << 16 | ch(8) << 8 | ch(0)
}

/// A stroke's path, smoothed: through the middles of its segments with
/// each point as a curve's control, so a pen's or a mouse's few points a
/// frame make a round line, not a polygon. Its ends are its first and
/// last points.
fn smooth(points: &[Point]) -> Vec<(f32, f32)> {
    let centre = |p: Point| (p.0 as f32 + 0.5, p.1 as f32 + 0.5);
    let mut points: Vec<(f32, f32)> = points.iter().copied().map(centre).collect();
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let mid = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let n = points.len();
    let mut out = vec![points[0]];
    for i in 1..n - 1 {
        let start = if i == 1 { points[0] } else { mid(points[i - 1], points[i]) };
        let end = if i == n - 2 { points[n - 1] } else { mid(points[i], points[i + 1]) };
        let control = points[i];
        let length = (control.0 - start.0).abs() + (control.1 - start.1).abs() + (end.0 - control.0).abs() + (end.1 - control.1).abs();
        let steps = ((length / 2.0) as usize).clamp(1, 64);
        for s in 1..=steps {
            let t = s as f32 / steps as f32;
            let u = 1.0 - t;
            out.push((u * u * start.0 + 2.0 * u * t * control.0 + t * t * end.0, u * u * start.1 + 2.0 * u * t * control.1 + t * t * end.1));
        }
    }
    out
}

/// An arrow from `from` to `to`: a line `width` wide and a head at `to`
/// that grows with it (never more than half the arrow).
fn arrow(mask: &mut Mask, from: Point, to: Point, width: i32) {
    let a = (from.0 as f32 + 0.5, from.1 as f32 + 0.5);
    let b = (to.0 as f32 + 0.5, to.1 as f32 + 0.5);
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = (dx * dx + dy * dy).sqrt();
    let r = width as f32 / 2.0;
    if length < 1.0 {
        mask.segment(a, a, r);
        return;
    }
    let (ux, uy) = (dx / length, dy / length);
    let head = (width as f32 * 3.0 + 6.0).min(length * 0.5);
    let half = head * 0.6;
    let base = (b.0 - ux * head, b.1 - uy * head);
    // The line goes into the head, where the head is wider than it.
    let end = (b.0 - ux * head * 0.5, b.1 - uy * head * 0.5);
    mask.segment(a, end, r);
    mask.triangle([b, (base.0 - uy * half, base.1 + ux * half), (base.0 + uy * half, base.1 - ux * half)]);
}

/// `to` moved so that the line from `from` is at a multiple of 45°
/// (Shift), its length kept along the nearest of those directions.
pub fn constrain_line(from: Point, to: Point) -> Point {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let (ax, ay) = (dx.abs(), dy.abs());
    // tan(22.5°) is about 0.414: nearer the axis than that, along it.
    if ay * 1000 <= ax * 414 {
        (to.0, from.1)
    } else if ax * 1000 <= ay * 414 {
        (from.0, to.1)
    } else {
        let d = (ax + ay) / 2;
        (from.0 + d * dx.signum(), from.1 + d * dy.signum())
    }
}

/// The box from `a` to `b`, both pixels in it; a square (Shift) of the
/// longer side, from `a` towards `b`.
fn box_of(a: Point, b: Point, square: bool) -> Rect {
    let mut b = b;
    if square {
        let side = (b.0 - a.0).abs().max((b.1 - a.1).abs());
        b = (a.0 + side * if b.0 < a.0 { -1 } else { 1 }, a.1 + side * if b.1 < a.1 { -1 } else { 1 });
    }
    Rect::new(a.0.min(b.0), a.1.min(b.1), a.0.max(b.0) + 1, a.1.max(b.1) + 1)
}

// ── The picture and its history ──────────────────────────────────────────

/// The picture as opened, the marks made on it in order (each with a
/// number of its own, so a change can be told from the one saved), and
/// those undone, to redo.
#[derive(Clone, Debug)]
pub struct Doc {
    base: Surface,
    marks: Vec<(u32, Mark)>,
    undone: Vec<(u32, Mark)>,
    next: u32,
    saved: u32,
    /// The picture with every mark but the last (the last is adjusted
    /// over it), and with all of them.
    under: Surface,
    picture: Surface,
}

impl Doc {
    pub fn new(base: Surface) -> Self {
        Self { under: base.clone(), picture: base.clone(), base, marks: Vec::new(), undone: Vec::new(), next: 1, saved: 0 }
    }

    /// The picture with every mark.
    pub fn picture(&self) -> &Surface {
        &self.picture
    }

    pub fn marks(&self) -> impl Iterator<Item = &Mark> {
        self.marks.iter().map(|(_, m)| m)
    }

    pub fn last(&self) -> Option<&Mark> {
        self.marks.last().map(|(_, m)| m)
    }

    /// A number for the picture as it is now (0: as opened).
    pub fn version(&self) -> u32 {
        self.marks.last().map_or(0, |(id, _)| *id)
    }

    /// Whether it differs from what was last saved.
    pub fn dirty(&self) -> bool {
        self.version() != self.saved
    }

    pub fn mark_saved(&mut self) {
        self.saved = self.version();
    }

    pub fn can_undo(&self) -> bool {
        !self.marks.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    /// Make a change (what was undone can no longer be redone).
    pub fn push(&mut self, mark: Mark) {
        self.undone.clear();
        let erase = matches!(mark, Mark::Erase { .. });
        if !erase {
            self.under = self.picture.clone();
            mark.apply(&mut self.picture);
        }
        self.marks.push((self.next, mark));
        self.next += 1;
        if erase {
            self.render();
        }
    }

    /// The numbers of the marks the eraser took out.
    fn erased(&self) -> Vec<u32> {
        self.marks.iter().filter_map(|(_, m)| if let Mark::Erase { id } = m { Some(*id) } else { None }).collect()
    }

    /// The marks that show (drawn, not erased), in the order they were
    /// made: each one's number, and its box in the picture as it is now
    /// (a crop since moves it).
    pub fn shown(&self) -> Vec<(u32, Rect)> {
        let erased = self.erased();
        let mut out = Vec::new();
        let mut offset = (0, 0);
        for (id, mark) in self.marks.iter().rev() {
            if let Mark::Crop(r) = mark {
                offset = (offset.0 + r.left, offset.1 + r.top);
                continue;
            }
            if mark.drawn() && !erased.contains(id) {
                let b = mark.bounds().offset(-offset.0, -offset.1).intersect(&self.picture.bounds());
                if !b.is_empty() {
                    out.push((*id, b));
                }
            }
        }
        out.reverse();
        out
    }

    /// The mark on top at `p` of the picture as it is now (within `slack`
    /// pixels): what the eraser takes out.
    pub fn mark_at(&self, p: Point, slack: i32) -> Option<u32> {
        let erased = self.erased();
        let mut q = p;
        for (id, mark) in self.marks.iter().rev() {
            if let Mark::Crop(r) = mark {
                q = (q.0 + r.left, q.1 + r.top);
                continue;
            }
            if mark.drawn() && !erased.contains(id) && mark.hits(q, slack) {
                return Some(*id);
            }
        }
        None
    }

    /// The mark numbered `id`.
    pub fn mark(&self, id: u32) -> Option<&Mark> {
        self.marks.iter().find(|(i, _)| *i == id).map(|(_, m)| m)
    }

    /// Change the last mark (a shape adjusted): one step for undo still.
    pub fn amend(&mut self, mark: Mark) {
        let Some(last) = self.marks.last_mut() else { return self.push(mark) };
        self.picture = self.under.clone();
        mark.apply(&mut self.picture);
        *last = (self.next, mark);
        self.next += 1;
    }

    /// Take the last change back: which it was.
    pub fn undo(&mut self) -> Option<&'static str> {
        let last = self.marks.pop()?;
        let name = last.1.name();
        self.undone.push(last);
        self.render();
        Some(name)
    }

    pub fn redo(&mut self) -> Option<&'static str> {
        let mark = self.undone.pop()?;
        let name = mark.1.name();
        if matches!(mark.1, Mark::Erase { .. }) {
            self.marks.push(mark);
            self.render();
            return Some(name);
        }
        self.under = self.picture.clone();
        mark.1.apply(&mut self.picture);
        self.marks.push(mark);
        Some(name)
    }

    /// The picture made again from the one opened: every mark but those
    /// erased.
    fn render(&mut self) {
        let erased = self.erased();
        let mut picture = self.base.clone();
        let count = self.marks.len();
        for (i, (id, mark)) in self.marks.iter().enumerate() {
            if i + 1 == count {
                self.under = picture.clone();
            }
            if !erased.contains(id) {
                mark.apply(&mut picture);
            }
        }
        if count == 0 {
            self.under = picture.clone();
        }
        self.picture = picture;
    }
}

// ── Shapes being adjusted ────────────────────────────────────────────────

/// An adjustable shape: an arrow's ends, or a box (a rectangle, a blur,
/// the crop).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Geometry {
    Line(Point, Point),
    Box(Rect),
}

/// What part of a shape the pointer took.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Grip {
    Start,
    End,
    Edges(Edges),
    Body,
}

impl Geometry {
    fn moved(self, dx: i32, dy: i32, bounds: Rect) -> Self {
        match self {
            Self::Box(r) => {
                let (w, h) = (r.width().min(bounds.width()), r.height().min(bounds.height()));
                let left = (r.left + dx).clamp(bounds.left, bounds.right - w);
                let top = (r.top + dy).clamp(bounds.top, bounds.bottom - h);
                Self::Box(Rect::sized(left, top, w, h))
            }
            Self::Line(a, b) => {
                let (lo_x, hi_x) = (a.0.min(b.0), a.0.max(b.0));
                let (lo_y, hi_y) = (a.1.min(b.1), a.1.max(b.1));
                let dx = dx.clamp(bounds.left - lo_x, (bounds.right - 1 - hi_x).max(bounds.left - lo_x));
                let dy = dy.clamp(bounds.top - lo_y, (bounds.bottom - 1 - hi_y).max(bounds.top - lo_y));
                Self::Line((a.0 + dx, a.1 + dy), (b.0 + dx, b.1 + dy))
            }
        }
    }

    /// Its end (Shift+arrows: a box's bottom right) or its start
    /// (Alt+arrows: a box's top left) moved, inside `bounds`.
    fn sized(self, dx: i32, dy: i32, start: bool, bounds: Rect) -> Self {
        let clamp = |p: Point| (p.0.clamp(bounds.left, bounds.right - 1), p.1.clamp(bounds.top, bounds.bottom - 1));
        match self {
            Self::Line(a, b) if start => Self::Line(clamp((a.0 + dx, a.1 + dy)), b),
            Self::Line(a, b) => Self::Line(a, clamp((b.0 + dx, b.1 + dy))),
            Self::Box(r) if start => Self::Box(Rect::new((r.left + dx).clamp(bounds.left, r.right - 1), (r.top + dy).clamp(bounds.top, r.bottom - 1), r.right, r.bottom)),
            Self::Box(r) => Self::Box(Rect::new(r.left, r.top, (r.right + dx).clamp(r.left + 1, bounds.right), (r.bottom + dy).clamp(r.top + 1, bounds.bottom))),
        }
    }

    /// The part of it at `p`, `grab` pixels of the picture away at most.
    fn grip_at(self, p: Point, grab: i32) -> Option<Grip> {
        let near = |a: Point| (a.0 - p.0).abs() <= grab && (a.1 - p.1).abs() <= grab;
        match self {
            Self::Line(a, b) => {
                if near(b) {
                    return Some(Grip::End);
                }
                if near(a) {
                    return Some(Grip::Start);
                }
                let (dx, dy) = ((b.0 - a.0) as f32, (b.1 - a.1) as f32);
                let length2 = dx * dx + dy * dy;
                let t = if length2 > 0.0 { (((p.0 - a.0) as f32 * dx + (p.1 - a.1) as f32 * dy) / length2).clamp(0.0, 1.0) } else { 0.0 };
                let (cx, cy) = (a.0 as f32 + t * dx - p.0 as f32, a.1 as f32 + t * dy - p.1 as f32);
                ((cx * cx + cy * cy).sqrt() <= grab as f32).then_some(Grip::Body)
            }
            Self::Box(r) => {
                if p.0 < r.left - grab || p.0 >= r.right + grab || p.1 < r.top - grab || p.1 >= r.bottom + grab {
                    return None;
                }
                let n = |a: i32, b: i32| (a - b).abs() <= grab;
                let edges = Edges { left: n(p.0, r.left), top: n(p.1, r.top), right: n(p.0, r.right - 1), bottom: n(p.1, r.bottom - 1) };
                if edges.left || edges.top || edges.right || edges.bottom {
                    return Some(Grip::Edges(edges));
                }
                r.contains(p.0, p.1).then_some(Grip::Body)
            }
        }
    }

    /// Dragged by `grip` from `start`, `d` pixels; Shift constrains an
    /// arrow's end to 45°.
    fn dragged(start: Self, grip: Grip, d: (i32, i32), shift: bool, bounds: Rect) -> Self {
        let clamp = |p: Point| (p.0.clamp(bounds.left, bounds.right - 1), p.1.clamp(bounds.top, bounds.bottom - 1));
        match (start, grip) {
            (_, Grip::Body) => start.moved(d.0, d.1, bounds),
            (Self::Line(a, b), Grip::End) => {
                let b = clamp((b.0 + d.0, b.1 + d.1));
                Self::Line(a, if shift { clamp(constrain_line(a, b)) } else { b })
            }
            (Self::Line(a, b), Grip::Start) => {
                let a = clamp((a.0 + d.0, a.1 + d.1));
                Self::Line(if shift { clamp(constrain_line(b, a)) } else { a }, b)
            }
            (Self::Box(s), Grip::Edges(e)) => {
                let mut r = s;
                if e.left {
                    r.left = (s.left + d.0).min(s.right - 1);
                }
                if e.right {
                    r.right = (s.right + d.0).max(s.left + 1);
                }
                if e.top {
                    r.top = (s.top + d.1).min(s.bottom - 1);
                }
                if e.bottom {
                    r.bottom = (s.bottom + d.1).max(s.top + 1);
                }
                let r = r.intersect(&bounds);
                Self::Box(if r.is_empty() { s } else { r })
            }
            (g, _) => g,
        }
    }
}

mod editor;
pub use editor::*;

#[cfg(test)]
mod tests;
