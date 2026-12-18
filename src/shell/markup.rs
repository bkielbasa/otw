//! Markup for a screenshot (#615): crop, pen, highlighter, arrow,
//! rectangle and blur, with undo, in a small window of the shell; then
//! copy or save. Opened from a screenshot's notice ("Edit") or right
//! after a capture (the overlay's "Then edit").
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
    Blur,
}

impl Tool {
    pub const ALL: [Tool; 6] = [Tool::Crop, Tool::Pen, Tool::Highlighter, Tool::Arrow, Tool::Rectangle, Tool::Blur];

    pub fn name(self) -> &'static str {
        match self {
            Self::Crop => "Crop",
            Self::Pen => "Pen",
            Self::Highlighter => "Highlighter",
            Self::Arrow => "Arrow",
            Self::Rectangle => "Rectangle",
            Self::Blur => "Blur",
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
            Self::Blur => 'B',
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
            Self::Blur => "blur",
        }
    }

    /// Its colour and width, kept apart from the other tools'.
    fn style_index(self) -> Option<usize> {
        match self {
            Self::Pen => Some(0),
            Self::Highlighter => Some(1),
            Self::Arrow => Some(2),
            Self::Rectangle => Some(3),
            _ => None,
        }
    }
}

/// The colours offered, with their names (keys 1 to 6).
pub const COLOURS: [(Rgb, &str); 6] = [(0xE53935, "Red"), (0xFFD600, "Yellow"), (0x43A047, "Green"), (0x1E88E5, "Blue"), (0x000000, "Black"), (0xFFFFFF, "White")];
/// The widths offered, in pixels at 100 % ([ and ] step through them).
pub const WIDTHS: [i32; 6] = [1, 2, 4, 8, 16, 32];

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
    /// The pen's, the highlighter's, the arrow's and the rectangle's.
    pub styles: [Style; 4],
    /// Blur blacks out rather than pixelates.
    pub solid: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        let red = |width| Style { colour: 0, width };
        Self { tool: Tool::Pen, styles: [red(4), Style { colour: 1, width: 16 }, red(4), red(4)], solid: false }
    }
}

impl Prefs {
    /// As kept in the registry: `tool=pen;pen=0/4;highlighter=1/16;...`.
    pub fn to_text(self) -> String {
        let mut out = format!("tool={}", if self.tool == Tool::Crop { Tool::Pen.key() } else { self.tool.key() });
        for tool in [Tool::Pen, Tool::Highlighter, Tool::Arrow, Tool::Rectangle] {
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
            } else if let Some(index) = Tool::ALL.into_iter().find(|t| t.key() == name).and_then(Tool::style_index) {
                let Some((colour, width)) = value.split_once('/') else { continue };
                if let (Ok(colour), Ok(width)) = (colour.parse::<usize>(), width.parse::<i32>()) {
                    if colour < COLOURS.len() && WIDTHS.contains(&width) {
                        prefs.styles[index] = Style { colour, width };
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
    /// `rect` pixelated in blocks of `block` pixels, or blacked out.
    Blur { rect: Rect, solid: bool, block: i32 },
    /// The picture cut to `rect`.
    Crop(Rect),
}

impl Mark {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Stroke { highlight: false, .. } => "pen line",
            Self::Stroke { highlight: true, .. } => "highlight",
            Self::Arrow { .. } => "arrow",
            Self::Rectangle { .. } => "rectangle",
            Self::Blur { .. } => "blur",
            Self::Crop(_) => "crop",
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
        }
    }

    /// Its shape, when it can be adjusted (an arrow, a rectangle, a blur).
    fn geometry(&self) -> Option<Geometry> {
        match self {
            Self::Arrow { from, to, .. } => Some(Geometry::Line(*from, *to)),
            Self::Rectangle { rect, .. } | Self::Blur { rect, .. } => Some(Geometry::Box(*rect)),
            _ => None,
        }
    }

    fn with_geometry(&self, g: Geometry) -> Self {
        match (self.clone(), g) {
            (Self::Arrow { colour, width, .. }, Geometry::Line(from, to)) => Self::Arrow { from, to, colour, width },
            (Self::Rectangle { colour, width, .. }, Geometry::Box(rect)) => Self::Rectangle { rect, colour, width },
            (Self::Blur { solid, block, .. }, Geometry::Box(rect)) => Self::Blur { rect, solid, block },
            (mark, _) => mark,
        }
    }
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
        self.under = self.picture.clone();
        mark.apply(&mut self.picture);
        self.marks.push((self.next, mark));
        self.next += 1;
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
        self.under = self.picture.clone();
        mark.1.apply(&mut self.picture);
        self.marks.push(mark);
        Some(name)
    }

    fn render(&mut self) {
        let mut picture = self.base.clone();
        let count = self.marks.len();
        for (i, (_, mark)) in self.marks.iter().enumerate() {
            if i + 1 == count {
                self.under = picture.clone();
            }
            mark.apply(&mut picture);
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

// ── The window ───────────────────────────────────────────────────────────

// Sizes at 100 %.
const CAPTION: i32 = 34;
const BAR: i32 = 44;
const BUTTON_H: i32 = 32;
const PAD: i32 = 8;
const GAP: i32 = 4;
const SWATCH: i32 = 26;
const HANDLE: i32 = 4;
const GRAB: i32 = 8;
/// A drag shorter than this (both ways, on the screen) is a click.
const CLICK: i32 = 3;
/// What the keys move with Ctrl.
const BIG_STEP: i32 = 10;
const MARGIN: i32 = 24;
/// The smallest block a blur pixelates in.
const BLOCK: i32 = 16;

/// A part of the window the pointer and the keyboard use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Tool(Tool),
    Undo,
    Redo,
    Colour(u8),
    Thinner,
    /// The width, in words (not focused).
    Width,
    Thicker,
    /// Blur's: pixelate or black out.
    BlurStyle,
    ApplyCrop,
    Copy,
    Save,
    SaveAs,
    Close,
    /// The question on closing with changes.
    Ask(Answer),
}

/// The answers to "Save the changes?".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Save,
    Discard,
    Cancel,
}

/// What a step of the editor comes to, for the shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    /// Put the picture on the clipboard.
    Copy,
    /// Write it over its file ([`Editor::closing`]: then close).
    Save,
    /// Ask where to save it.
    SaveAs,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drag {
    None,
    /// The caption, grabbed at this offset from the window's corner.
    Window((i32, i32)),
    /// A pen or highlighter line.
    Stroke,
    /// A new shape (or crop) from `anchor`; `started` once it has moved
    /// further than a click.
    Draw { anchor: Point, down: (i32, i32), started: bool },
    /// A shape (or the crop) adjusted by a grip, from `from`.
    Adjust { grip: Grip, from: Point, start: Geometry },
}

/// The markup window.
#[derive(Clone, Debug)]
pub struct Editor {
    pub doc: Doc,
    /// The file it edits (a guest path) and its name.
    pub path: String,
    pub rect: Rect,
    pub prefs: Prefs,
    /// The tool before Crop (Crop goes back to it once applied).
    before_crop: Tool,
    /// The crop being chosen (in Crop), over the whole picture.
    pub crop: Option<Rect>,
    /// A pen or highlighter line being drawn.
    live: Option<Mark>,
    /// The last mark (an arrow, a rectangle, a blur) can be adjusted.
    pub selected: bool,
    /// The keyboard's pen: where it is, and whether it is down.
    pub pen: Option<Point>,
    pub pen_down: bool,
    drag: Drag,
    pub focus: Focus<Part>,
    /// The picture has the keyboard and shows it (after a key).
    canvas_ring: bool,
    hot: Option<Part>,
    /// "Save the changes?" is asked (closing with changes).
    pub asking: bool,
    /// Close once saved (Save in the question).
    pub closing: bool,
    /// What just happened, shown under the picture and said first.
    pub message: Option<String>,
    pointer: (i32, i32),
    mods: Mods,
    scale: Scale,
}

impl Editor {
    /// The window over `picture` (the file at `path`), on a screen of
    /// `screen` with a taskbar `taskbar` tall, with the user's `prefs`.
    pub fn new(picture: Surface, path: &str, prefs: Prefs, screen: (i32, i32), taskbar: i32, scale: Scale) -> Self {
        let mut editor = Self {
            doc: Doc::new(picture),
            path: path.into(),
            rect: window_rect(screen, taskbar, scale),
            prefs,
            before_crop: Tool::Pen,
            crop: None,
            live: None,
            selected: false,
            pen: None,
            pen_down: false,
            drag: Drag::None,
            focus: Focus::default(),
            canvas_ring: false,
            hot: None,
            asking: false,
            closing: false,
            message: None,
            pointer: (0, 0),
            mods: Mods::default(),
            scale,
        };
        if editor.prefs.tool == Tool::Crop {
            editor.prefs.tool = Tool::Pen;
        }
        editor
    }

    pub fn scale(&self) -> Scale {
        self.scale
    }

    pub fn tool(&self) -> Tool {
        self.prefs.tool
    }

    /// The file's name.
    pub fn name(&self) -> &str {
        self.path.rsplit(['\\', '/']).next().unwrap_or(&self.path)
    }

    pub fn title(&self) -> String {
        format!("{}{} - Markup", if self.doc.dirty() { "*" } else { "" }, self.name())
    }

    /// The picture as it is to be copied or saved: what is being drawn
    /// goes in first, and a crop chosen is applied.
    pub fn finished(&mut self) -> &Surface {
        self.settle();
        self.doc.picture()
    }

    /// Saved where it was (or, after Save as, at `path`).
    pub fn saved(&mut self, path: Option<&str>) {
        if let Some(path) = path {
            self.path = path.into();
        }
        self.doc.mark_saved();
        self.message = Some("Saved.".into());
    }

    /// The modifiers now (Shift constrains a drag while it goes on).
    pub fn set_mods(&mut self, mods: Mods) -> bool {
        let changed = self.mods.shift != mods.shift;
        self.mods = mods;
        if changed && !matches!(self.drag, Drag::None | Drag::Window(_)) {
            let (x, y) = self.pointer;
            self.drag_to(x, y);
            return true;
        }
        false
    }

    // ── Where things are ─────────────────────────────────────────────────

    pub fn caption_rect(&self) -> Rect {
        Rect::new(self.rect.left, self.rect.top, self.rect.right, self.rect.top + self.scale.px(CAPTION))
    }

    fn tools_row(&self) -> Rect {
        let top = self.caption_rect().bottom;
        Rect::new(self.rect.left, top, self.rect.right, top + self.scale.px(BAR))
    }

    fn options_row(&self) -> Rect {
        let top = self.tools_row().bottom;
        Rect::new(self.rect.left, top, self.rect.right, top + self.scale.px(BAR))
    }

    fn bottom_row(&self) -> Rect {
        Rect::new(self.rect.left, self.rect.bottom - self.scale.px(BAR), self.rect.right, self.rect.bottom)
    }

    /// Where the picture is shown, round it a margin.
    pub fn canvas(&self) -> Rect {
        let pad = self.scale.px(PAD);
        Rect::new(self.rect.left + pad, self.options_row().bottom, self.rect.right - pad, self.bottom_row().top)
    }

    /// Where the picture is: fitted in the canvas, centred, never larger
    /// than its own pixels.
    pub fn view(&self) -> Rect {
        let c = self.canvas().inflate(-self.scale.px(PAD), -self.scale.px(PAD));
        let (pw, ph) = (self.doc.picture().width.max(1), self.doc.picture().height.max(1));
        let (cw, ch) = (c.width().max(1), c.height().max(1));
        let (vw, vh) = if pw <= cw && ph <= ch {
            (pw, ph)
        } else if pw as i64 * ch as i64 > ph as i64 * cw as i64 {
            (cw, ((ph as i64 * cw as i64) / pw as i64).max(1) as i32)
        } else {
            (((pw as i64 * ch as i64) / ph as i64).max(1) as i32, ch)
        };
        Rect::sized(c.left + (cw - vw) / 2, c.top + (ch - vh) / 2, vw, vh)
    }

    /// How large the picture shows, in percent.
    pub fn zoom(&self) -> i32 {
        (self.view().width() as i64 * 100 / self.doc.picture().width.max(1) as i64) as i32
    }

    /// The picture's pixel under the screen's (x, y) (outside it too).
    pub fn to_picture(&self, x: i32, y: i32) -> Point {
        let v = self.view();
        let (pw, ph) = (self.doc.picture().width as i64, self.doc.picture().height as i64);
        let fx = ((x - v.left) as i64 * pw).div_euclid(v.width().max(1) as i64);
        let fy = ((y - v.top) as i64 * ph).div_euclid(v.height().max(1) as i64);
        (fx as i32, fy as i32)
    }

    /// Where the picture's pixel `p` (its top left) is on the screen.
    pub fn to_screen(&self, p: Point) -> (i32, i32) {
        let v = self.view();
        let (pw, ph) = (self.doc.picture().width.max(1) as i64, self.doc.picture().height.max(1) as i64);
        (v.left + (p.0 as i64 * v.width() as i64 / pw) as i32, v.top + (p.1 as i64 * v.height() as i64 / ph) as i32)
    }

    fn bounds(&self) -> Rect {
        self.doc.picture().bounds()
    }

    fn clamp(&self, p: Point) -> Point {
        let b = self.bounds();
        (p.0.clamp(b.left, (b.right - 1).max(b.left)), p.1.clamp(b.top, (b.bottom - 1).max(b.top)))
    }

    /// A screen distance in the picture's pixels (at least one).
    fn picture_px(&self, screen: i32) -> i32 {
        let v = self.view();
        ((screen as i64 * self.doc.picture().width as i64 + v.width() as i64 - 1) / v.width().max(1) as i64).max(1) as i32
    }

    /// The width of the current tool, in the picture's pixels.
    fn width_px(&self, style: Style) -> i32 {
        self.scale.px(style.width).max(1)
    }

    fn style(&self) -> Option<Style> {
        self.prefs.tool.style_index().map(|i| self.prefs.styles[i])
    }

    fn block(&self, rect: Rect) -> i32 {
        self.scale.px(BLOCK).max(rect.width().min(rect.height()) / 4).max(1)
    }

    /// The adjustable shape now: the crop, or the last mark when selected.
    pub fn adjustable(&self) -> Option<Geometry> {
        if let Some(crop) = self.crop {
            return Some(Geometry::Box(crop));
        }
        self.selected.then(|| self.doc.last().and_then(Mark::geometry)).flatten()
    }

    fn set_adjustable(&mut self, g: Geometry) {
        if self.crop.is_some() {
            if let Geometry::Box(r) = g {
                self.crop = Some(r);
            }
            return;
        }
        if let Some(mark) = self.doc.last().filter(|_| self.selected).cloned() {
            let mut mark = mark.with_geometry(g);
            if let Mark::Blur { rect, block, .. } = &mut mark {
                *block = self.scale.px(BLOCK).max(rect.width().min(rect.height()) / 4).max(1);
            }
            self.doc.amend(mark);
        }
    }

    /// A new shape of the tool's, `g`.
    fn shape(&self, g: Geometry) -> Option<Mark> {
        let style = self.style();
        match (self.prefs.tool, g) {
            (Tool::Arrow, Geometry::Line(from, to)) => Some(Mark::Arrow { from, to, colour: style?.rgb(), width: self.width_px(style?) }),
            (Tool::Rectangle, Geometry::Box(rect)) => Some(Mark::Rectangle { rect, colour: style?.rgb(), width: self.width_px(style?) }),
            (Tool::Blur, Geometry::Box(rect)) => Some(Mark::Blur { rect, solid: self.prefs.solid, block: self.block(rect) }),
            _ => None,
        }
    }

    /// The labels' tier: 0 with the keys, 1 without, 2 the tools by
    /// letter (a narrow window, or a large scale).
    fn tier(&self) -> u8 {
        let s = self.scale;
        let room = self.rect.width() - 2 * s.px(PAD);
        for tier in 0..3u8 {
            let tools: i32 = Tool::ALL.iter().map(|t| button_width(t.name(), &t.letter().to_string(), tier, s)).sum();
            let rest = button_width("Undo", "Ctrl+Z", tier.min(1), s) + button_width("Redo", "Ctrl+Y", tier.min(1), s);
            if tools + rest + s.px(GAP) * 8 + s.px(16) <= room {
                return tier;
            }
        }
        2
    }

    /// The parts, in reading order.
    pub fn items(&self) -> Vec<Item<Part>> {
        let s = self.scale;
        let mut items = Vec::new();
        if self.asking {
            let ask = self.ask_rect();
            let labels = [(Answer::Save, "Save", "S"), (Answer::Discard, "Don't save", "N"), (Answer::Cancel, "Cancel", "Esc")];
            let widths: Vec<i32> = labels.iter().map(|(_, l, k)| button_width(l, k, 0, s)).collect();
            let total: i32 = widths.iter().sum::<i32>() + s.px(GAP) * 2;
            let mut x = ask.left + (ask.width() - total) / 2;
            let top = ask.bottom - s.px(PAD + BUTTON_H + PAD);
            for ((answer, label, key), w) in labels.into_iter().zip(widths) {
                items.push(Item::new(Part::Ask(answer), Rect::sized(x, top, w, s.px(BUTTON_H)), Role::Button, label, format!("shortcut {key}")));
                x += w + s.px(GAP);
            }
            return items;
        }
        let tier = self.tier();
        let pad = s.px(PAD);
        let gap = s.px(GAP);
        let h = s.px(BUTTON_H);
        // The tools; Undo and Redo at the right.
        let row = self.tools_row();
        let top = row.top + (row.height() - h) / 2;
        let mut x = self.rect.left + pad;
        for tool in Tool::ALL {
            let w = button_width(tool.name(), &tool.letter().to_string(), tier, s);
            let on = self.prefs.tool == tool;
            items.push(Item::new(Part::Tool(tool), Rect::sized(x, top, w, h), Role::Toggle, tool.name(), format!("{}, shortcut {}", if on { "On" } else { "Off" }, tool.letter())));
            x += w + gap;
        }
        let redo_w = button_width("Redo", "Ctrl+Y", tier.min(1), s);
        let undo_w = button_width("Undo", "Ctrl+Z", tier.min(1), s);
        let right = self.rect.right - pad;
        items.push(Item::new(Part::Undo, Rect::sized(right - redo_w - gap - undo_w, top, undo_w, h), Role::Button, "Undo", "shortcut Ctrl+Z").disabled(!self.doc.can_undo() && !self.has_live()));
        items.push(Item::new(Part::Redo, Rect::sized(right - redo_w, top, redo_w, h), Role::Button, "Redo", "shortcut Ctrl+Y").disabled(!self.doc.can_redo()));
        // The tool's options.
        let row = self.options_row();
        let top = row.top + (row.height() - h) / 2;
        let mut x = self.rect.left + pad;
        match self.prefs.tool {
            Tool::Crop => {
                let w = button_width("Apply crop", "Enter", tier.min(1), s);
                items.push(Item::new(Part::ApplyCrop, Rect::sized(x, top, w, h), Role::Button, "Apply crop", "shortcut Enter"));
            }
            Tool::Blur => {
                let label = if self.prefs.solid { "Black box" } else { "Pixelate" };
                let w = button_width("Black box", "B", tier.min(1), s).max(button_width("Pixelate", "B", tier.min(1), s));
                items.push(Item::new(Part::BlurStyle, Rect::sized(x, top, w, h), Role::Button, "Blur style", format!("{label}, shortcut B")));
            }
            _ => {
                let style = self.style().expect("a styled tool");
                let side = s.px(SWATCH);
                let sy = row.top + (row.height() - side) / 2;
                for (i, (_, name)) in COLOURS.iter().enumerate() {
                    let on = style.colour == i;
                    items.push(Item::new(Part::Colour(i as u8), Rect::sized(x, sy, side, side), Role::Toggle, *name, format!("{}, shortcut {}", if on { "On" } else { "Off" }, i + 1)));
                    x += side + s.px(6);
                }
                x += s.px(12);
                let words = format!("{} pixels", style.width);
                items.push(Item::new(Part::Thinner, Rect::sized(x, top, h, h), Role::Button, "Thinner", format!("{words}, shortcut [")).disabled(style.width <= WIDTHS[0]));
                x += h + gap;
                let w = panel::width("32 px", false, TEXT, s) + s.px(8);
                items.push(Item::new(Part::Width, Rect::sized(x, top, w, h), Role::Text, format!("{} px", style.width), ""));
                x += w + gap;
                items.push(Item::new(Part::Thicker, Rect::sized(x, top, h, h), Role::Button, "Thicker", format!("{words}, shortcut ]")).disabled(style.width >= WIDTHS[WIDTHS.len() - 1]));
            }
        }
        // Copy and save, at the bottom right; the window's ×.
        let row = self.bottom_row();
        let top = row.top + (row.height() - h) / 2;
        let actions = [(Part::Copy, "Copy", "Ctrl+C"), (Part::Save, "Save", "Ctrl+S"), (Part::SaveAs, "Save as...", "Ctrl+Shift+S")];
        let widths: Vec<i32> = actions.iter().map(|(_, l, k)| button_width(l, k, tier.min(1), s)).collect();
        let mut x = self.rect.right - pad - widths.iter().sum::<i32>() - gap * 2;
        for ((part, label, key), w) in actions.into_iter().zip(widths) {
            items.push(Item::new(part, Rect::sized(x, top, w, h), Role::Button, label, format!("shortcut {key}")));
            x += w + gap;
        }
        let cap = self.caption_rect();
        let close = s.px(CAPTION - 8);
        items.push(Item::new(Part::Close, Rect::sized(cap.right - s.px(4) - close, cap.top + (cap.height() - close) / 2, close, close), Role::Button, "Close", "shortcut Escape"));
        items
    }

    /// The question's box, over the picture.
    fn ask_rect(&self) -> Rect {
        let s = self.scale;
        let c = self.canvas();
        let w = s.px(420).min(c.width());
        let h = s.px(PAD * 3 + 20 + BUTTON_H + PAD * 2);
        Rect::sized(c.left + (c.width() - w) / 2, c.top + (c.height() - h) / 2, w, h)
    }

    fn ask_text(&self) -> String {
        format!("Save the changes to {}?", self.name())
    }

    fn has_live(&self) -> bool {
        self.live.is_some() || self.crop.is_some_and(|c| c != self.bounds())
    }

    // ── Doing things ─────────────────────────────────────────────────────

    /// What is being drawn goes in, a crop chosen is applied.
    fn settle(&mut self) {
        if let Some(mark) = self.live.take() {
            self.doc.push(mark);
        }
        self.pen_down = false;
        if self.crop.is_some() {
            self.apply_crop();
        }
    }

    pub fn set_tool(&mut self, tool: Tool) -> Outcome {
        if tool == self.prefs.tool {
            // Blur again: pixelate or black out.
            if tool == Tool::Blur {
                return self.toggle_blur();
            }
            return Outcome::Redraw;
        }
        self.settle();
        self.selected = false;
        if tool == Tool::Crop {
            self.before_crop = self.prefs.tool;
            self.crop = Some(self.bounds());
        }
        self.prefs.tool = tool;
        self.message = None;
        Outcome::Redraw
    }

    fn toggle_blur(&mut self) -> Outcome {
        self.prefs.solid = !self.prefs.solid;
        if let Some(Mark::Blur { rect, block, .. }) = self.doc.last().filter(|_| self.selected).cloned() {
            self.doc.amend(Mark::Blur { rect, block, solid: self.prefs.solid });
        }
        Outcome::Redraw
    }

    fn apply_crop(&mut self) -> Outcome {
        let Some(rect) = self.crop.take() else { return Outcome::Nothing };
        let tool = core::mem::replace(&mut self.prefs.tool, self.before_crop);
        debug_assert_eq!(tool, Tool::Crop);
        if rect != self.bounds() && !rect.is_empty() {
            self.doc.push(Mark::Crop(rect));
            self.message = Some(format!("Cropped to {} by {} pixels.", rect.width(), rect.height()));
            self.pen = None;
        }
        Outcome::Redraw
    }

    /// A colour (1 to 6), for the tool and the shape just drawn.
    fn set_colour(&mut self, colour: usize) -> Outcome {
        let Some(index) = self.prefs.tool.style_index() else { return Outcome::Nothing };
        self.prefs.styles[index].colour = colour;
        self.restyle_selected();
        Outcome::Redraw
    }

    fn step_width(&mut self, by: i32) -> Outcome {
        let Some(index) = self.prefs.tool.style_index() else { return Outcome::Nothing };
        let at = WIDTHS.iter().position(|&w| w == self.prefs.styles[index].width).unwrap_or(2) as i32;
        let to = (at + by).clamp(0, WIDTHS.len() as i32 - 1) as usize;
        self.prefs.styles[index].width = WIDTHS[to];
        self.restyle_selected();
        Outcome::Redraw
    }

    /// The shape just drawn takes the tool's colour and width (macOS).
    fn restyle_selected(&mut self) {
        let Some(style) = self.style() else { return };
        let (colour, width) = (style.rgb(), self.width_px(style));
        let mark = match self.doc.last().filter(|_| self.selected).cloned() {
            Some(Mark::Arrow { from, to, .. }) => Mark::Arrow { from, to, colour, width },
            Some(Mark::Rectangle { rect, .. }) => Mark::Rectangle { rect, colour, width },
            _ => return,
        };
        self.doc.amend(mark);
    }

    pub fn undo(&mut self) -> Outcome {
        // What is being drawn goes first.
        if self.live.take().is_some() {
            self.pen_down = false;
            return Outcome::Redraw;
        }
        if self.crop.is_some_and(|c| c != self.bounds()) {
            self.crop = Some(self.bounds());
            return Outcome::Redraw;
        }
        self.selected = false;
        self.message = Some(match self.doc.undo() {
            Some(name) => format!("Undone: {name}."),
            None => "Nothing to undo.".into(),
        });
        self.after_history();
        Outcome::Redraw
    }

    pub fn redo(&mut self) -> Outcome {
        self.live = None;
        self.pen_down = false;
        self.selected = false;
        self.message = Some(match self.doc.redo() {
            Some(name) => format!("Redone: {name}."),
            None => "Nothing to redo.".into(),
        });
        self.after_history();
        Outcome::Redraw
    }

    /// The picture may have changed size: the crop and the pen stay on it.
    fn after_history(&mut self) {
        if self.crop.is_some() {
            self.crop = Some(self.bounds());
        }
        if let Some(p) = self.pen {
            self.pen = Some(self.clamp(p));
        }
    }

    /// Esc, or the ×: close, asking first when there are changes.
    pub fn request_close(&mut self) -> Outcome {
        self.settle();
        if self.doc.dirty() {
            self.asking = true;
            self.focus = Focus { id: Some(Part::Ask(Answer::Save)), ring: true };
            return Outcome::Redraw;
        }
        Outcome::Close
    }

    fn answer(&mut self, answer: Answer) -> Outcome {
        self.asking = false;
        self.focus = Focus::default();
        match answer {
            Answer::Save => {
                self.closing = true;
                Outcome::Save
            }
            Answer::Discard => Outcome::Close,
            Answer::Cancel => Outcome::Redraw,
        }
    }

    fn activate(&mut self, part: Part) -> Outcome {
        match part {
            Part::Tool(tool) => self.set_tool(tool),
            Part::Undo => self.undo(),
            Part::Redo => self.redo(),
            Part::Colour(i) => self.set_colour(i as usize),
            Part::Thinner => self.step_width(-1),
            Part::Thicker => self.step_width(1),
            Part::Width => Outcome::Nothing,
            Part::BlurStyle => self.toggle_blur(),
            Part::ApplyCrop => self.apply_crop(),
            Part::Copy => {
                self.settle();
                self.message = Some("Copied to the clipboard.".into());
                Outcome::Copy
            }
            Part::Save => {
                self.settle();
                Outcome::Save
            }
            Part::SaveAs => {
                self.settle();
                Outcome::SaveAs
            }
            Part::Close => self.request_close(),
            Part::Ask(answer) => self.answer(answer),
        }
    }

    // ── The pointer ──────────────────────────────────────────────────────

    /// The pointer's shape at (x, y).
    pub fn cursor(&self, x: i32, y: i32) -> Shape {
        match self.drag {
            Drag::Adjust { grip, .. } => return grip_shape(grip),
            Drag::Stroke | Drag::Draw { .. } => return Shape::Cross,
            _ => {}
        }
        if self.asking || !self.canvas().contains(x, y) || panel::hit(&self.items(), x, y).is_some() {
            return Shape::Arrow;
        }
        let p = self.to_picture(x, y);
        if let Some(grip) = self.adjustable().and_then(|g| g.grip_at(p, self.picture_px(self.scale.px(GRAB)))) {
            return grip_shape(grip);
        }
        Shape::Cross
    }

    pub fn pointer_move(&mut self, x: i32, y: i32) -> Outcome {
        self.pointer = (x, y);
        let hot = if self.asking || matches!(self.drag, Drag::None) { panel::hit(&self.items(), x, y) } else { None };
        let changed = core::mem::replace(&mut self.hot, hot) != hot;
        if matches!(self.drag, Drag::None) {
            return if changed { Outcome::Redraw } else { Outcome::Nothing };
        }
        self.drag_to(x, y);
        Outcome::Redraw
    }

    fn drag_to(&mut self, x: i32, y: i32) {
        let p = self.to_picture(x, y);
        let shift = self.mods.shift;
        match self.drag {
            Drag::None => {}
            Drag::Window((gx, gy)) => {
                let (w, h) = (self.rect.width(), self.rect.height());
                self.rect = Rect::sized(x - gx, (y - gy).max(0), w, h);
            }
            Drag::Stroke => {
                if let Some(Mark::Stroke { points, .. }) = &mut self.live {
                    if shift {
                        // Straight, from where it began.
                        points.truncate(1);
                        points.push(p);
                    } else if points.last() != Some(&p) {
                        points.push(p);
                    }
                }
            }
            Drag::Draw { anchor, down, started } => {
                if !started && (x - down.0).abs() < self.scale.px(CLICK) && (y - down.1).abs() < self.scale.px(CLICK) {
                    return;
                }
                let p = self.clamp(p);
                let g = match self.prefs.tool {
                    Tool::Arrow => Geometry::Line(anchor, if shift { self.clamp(constrain_line(anchor, p)) } else { p }),
                    _ => Geometry::Box(box_of(anchor, p, shift).intersect(&self.bounds())),
                };
                if self.prefs.tool == Tool::Crop {
                    self.crop = match g {
                        Geometry::Box(r) if !r.is_empty() => Some(r),
                        _ => self.crop,
                    };
                } else if !started {
                    if let Some(mark) = self.shape(g) {
                        self.doc.push(mark);
                        self.selected = true;
                    }
                } else {
                    self.set_adjustable(g);
                }
                self.drag = Drag::Draw { anchor, down, started: true };
            }
            Drag::Adjust { grip, from, start } => {
                let g = Geometry::dragged(start, grip, (p.0 - from.0, p.1 - from.1), shift, self.bounds());
                self.set_adjustable(g);
            }
        }
    }

    /// The left button down at (x, y) (the right one does nothing).
    pub fn pointer_down(&mut self, x: i32, y: i32, left: bool) -> Outcome {
        self.pointer = (x, y);
        if !left {
            return Outcome::Nothing;
        }
        self.focus.ring = false;
        self.canvas_ring = false;
        if let Some(part) = panel::hit(&self.items(), x, y) {
            self.hot = Some(part);
            if self.items().iter().any(|i| i.id == part && !i.enabled) {
                return Outcome::Nothing;
            }
            self.focus.id = None;
            return self.activate(part);
        }
        if self.asking {
            return Outcome::Nothing;
        }
        if self.caption_rect().contains(x, y) {
            self.drag = Drag::Window((x - self.rect.left, y - self.rect.top));
            return Outcome::Nothing;
        }
        if !self.canvas().contains(x, y) {
            return Outcome::Nothing;
        }
        self.focus.id = None;
        self.message = None;
        let p = self.to_picture(x, y);
        let tool = self.prefs.tool;
        // A grip of the shape just drawn (or of the crop).
        if let Some(g) = self.adjustable() {
            if let Some(grip) = g.grip_at(p, self.picture_px(self.scale.px(GRAB))) {
                self.drag = Drag::Adjust { grip, from: p, start: g };
                return Outcome::Redraw;
            }
        }
        match tool {
            Tool::Pen | Tool::Highlighter => {
                self.selected = false;
                if let Some(mark) = self.live.take() {
                    self.doc.push(mark);
                }
                self.pen_down = false;
                let style = self.style().expect("styled");
                self.live = Some(Mark::Stroke { points: vec![p], colour: style.rgb(), width: self.width_px(style), highlight: tool == Tool::Highlighter });
                self.drag = Drag::Stroke;
            }
            _ => {
                self.selected = false;
                self.drag = Drag::Draw { anchor: self.clamp(p), down: (x, y), started: false };
            }
        }
        Outcome::Redraw
    }

    pub fn pointer_up(&mut self, x: i32, y: i32) -> Outcome {
        self.drag_to(x, y);
        match core::mem::replace(&mut self.drag, Drag::None) {
            Drag::Stroke => {
                if let Some(mark) = self.live.take() {
                    self.doc.push(mark);
                }
                Outcome::Redraw
            }
            Drag::None | Drag::Window(_) => Outcome::Nothing,
            _ => Outcome::Redraw,
        }
    }

    /// Whether a drag goes on (the pointer is the window's until it ends).
    pub fn dragging(&self) -> bool {
        !matches!(self.drag, Drag::None)
    }

    // ── The keyboard ─────────────────────────────────────────────────────

    pub fn key(&mut self, key: Key, mods: Mods) -> Outcome {
        self.mods = mods;
        if self.asking {
            return self.ask_key(key, mods);
        }
        let letter = match key {
            Key::Char(c) => Some(c.to_ascii_lowercase()),
            _ => None,
        };
        if mods.ctrl && !mods.alt {
            match letter {
                Some('z') if mods.shift => return self.redo(),
                Some('z') => return self.undo(),
                Some('y') => return self.redo(),
                Some('c') => return self.activate(Part::Copy),
                Some('s') if mods.shift => return self.activate(Part::SaveAs),
                Some('s') => return self.activate(Part::Save),
                Some('w') => return self.request_close(),
                _ => {}
            }
        }
        let items = self.items();
        if key == Key::Tab {
            // Through the parts, and from the last back to the picture.
            let current = self.focus.index(&items);
            let next = panel::tab(&items, current, mods.shift);
            let wrapped = match (current, next) {
                (Some(c), Some(n)) => if mods.shift { n > c } else { n < c },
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
            if let Some(c) = letter {
                if let Some(tool) = Tool::of_letter(c) {
                    return self.set_tool(tool);
                }
                match c {
                    '1'..='6' => return self.set_colour(c as usize - '1' as usize),
                    '[' | '-' => return self.step_width(-1),
                    ']' | '=' | '+' => return self.step_width(1),
                    _ => {}
                }
            }
        }
        if key == Key::Escape {
            return self.escape();
        }
        self.canvas_key(key, mods)
    }

    fn ask_key(&mut self, key: Key, mods: Mods) -> Outcome {
        let items = self.items();
        match key {
            Key::Escape => self.answer(Answer::Cancel),
            Key::Char('s' | 'S') => self.answer(Answer::Save),
            Key::Char('n' | 'N' | 'd' | 'D') => self.answer(Answer::Discard),
            _ => match panel::key(&items, &mut self.focus, key, mods) {
                panel::KeyAct::Activate(part) => self.activate(part),
                panel::KeyAct::Moved => Outcome::Redraw,
                _ => Outcome::Nothing,
            },
        }
    }

    /// Esc: what is being done is let go, else the window closes.
    fn escape(&mut self) -> Outcome {
        // From the toolbar: back to the picture.
        if self.focus.id.is_some() {
            self.focus = Focus::default();
            self.canvas_ring = true;
            return Outcome::Redraw;
        }
        if self.live.take().is_some() {
            self.pen_down = false;
            return Outcome::Redraw;
        }
        if let Some(crop) = self.crop {
            if crop != self.bounds() {
                self.crop = Some(self.bounds());
            } else {
                self.crop = None;
                self.prefs.tool = self.before_crop;
            }
            return Outcome::Redraw;
        }
        if self.selected {
            self.selected = false;
            return Outcome::Redraw;
        }
        self.request_close()
    }

    /// A key with the picture having the keyboard.
    fn canvas_key(&mut self, key: Key, mods: Mods) -> Outcome {
        let arrow = match key {
            Key::Left => Some((-1, 0)),
            Key::Right => Some((1, 0)),
            Key::Up => Some((0, -1)),
            Key::Down => Some((0, 1)),
            _ => None,
        };
        if arrow.is_none() && !matches!(key, Key::Enter | Key::Delete | Key::Backspace) {
            return Outcome::Nothing;
        }
        self.canvas_ring = true;
        self.message = None;
        let step = if mods.ctrl { self.scale.px(BIG_STEP).max(BIG_STEP) } else { 1 };
        let b = self.bounds();
        let (w, h) = (b.width(), b.height());
        match self.prefs.tool {
            Tool::Pen | Tool::Highlighter => {
                let at = self.pen.unwrap_or((w / 2, h / 2));
                match (key, arrow) {
                    (_, Some((dx, dy))) => {
                        let to = self.clamp((at.0 + dx * step, at.1 + dy * step));
                        self.pen = Some(to);
                        if let (true, Some(Mark::Stroke { points, .. })) = (self.pen_down, &mut self.live) {
                            points.push(to);
                        }
                    }
                    (Key::Enter, _) if self.pen_down => {
                        if let Some(mark) = self.live.take() {
                            self.doc.push(mark);
                        }
                        self.pen_down = false;
                    }
                    (Key::Enter, _) => {
                        let style = self.style().expect("styled");
                        self.pen = Some(at);
                        self.selected = false;
                        self.live = Some(Mark::Stroke { points: vec![at], colour: style.rgb(), width: self.width_px(style), highlight: self.prefs.tool == Tool::Highlighter });
                        self.pen_down = true;
                    }
                    _ => return Outcome::Nothing,
                }
                Outcome::Redraw
            }
            Tool::Crop => {
                let crop = self.crop.unwrap_or(b);
                match (key, arrow) {
                    (Key::Enter, _) => self.apply_crop(),
                    (_, Some((dx, dy))) => {
                        let g = Geometry::Box(crop);
                        let g = if mods.shift { g.sized(dx * step, dy * step, false, b) } else if mods.alt { g.sized(dx * step, dy * step, true, b) } else { g.moved(dx * step, dy * step, b) };
                        if let Geometry::Box(r) = g {
                            self.crop = Some(r);
                        }
                        Outcome::Redraw
                    }
                    _ => Outcome::Nothing,
                }
            }
            _ => {
                let current = self.adjustable();
                match (key, arrow, current) {
                    (Key::Delete | Key::Backspace, _, Some(_)) => {
                        self.selected = false;
                        self.doc.undo();
                        self.message = Some("Removed.".into());
                        Outcome::Redraw
                    }
                    (Key::Enter, _, Some(_)) => {
                        // Kept: the next arrow makes another.
                        self.selected = false;
                        Outcome::Redraw
                    }
                    (Key::Enter, _, None) | (_, Some(_), None) => {
                        let g = if self.prefs.tool == Tool::Arrow {
                            Geometry::Line((w / 4, h / 4), ((w / 2).max(w / 4 + 1).min(w - 1), (h / 2).max(h / 4 + 1).min(h - 1)))
                        } else {
                            Geometry::Box(Rect::sized(w / 4, h / 4, (w / 2).max(1), (h / 2).max(1)))
                        };
                        if let Some(mark) = self.shape(g) {
                            self.doc.push(mark);
                            self.selected = true;
                        }
                        Outcome::Redraw
                    }
                    (_, Some((dx, dy)), Some(g)) => {
                        let g = if mods.shift { g.sized(dx * step, dy * step, false, b) } else if mods.alt { g.sized(dx * step, dy * step, true, b) } else { g.moved(dx * step, dy * step, b) };
                        self.set_adjustable(g);
                        Outcome::Redraw
                    }
                    _ => Outcome::Nothing,
                }
            }
        }
    }

    // ── Words ────────────────────────────────────────────────────────────

    /// What a screen reader says now: the part with the keyboard, else
    /// the picture, the tool, what is being drawn and the keys.
    pub fn spoken(&self) -> String {
        let items = self.items();
        if self.asking {
            let part = self.focus.item(&items).map(panel::describe).unwrap_or_default();
            return format!("{} {part}. S saves, N closes without saving, Escape goes back.", self.ask_text());
        }
        if let Some(item) = self.focus.item(&items) {
            return panel::describe(item);
        }
        let mut words = String::new();
        if let Some(message) = &self.message {
            words.push_str(message);
            words.push(' ');
        }
        let picture = self.doc.picture();
        words.push_str(&format!("Markup, {}, {} by {} pixels", self.name(), picture.width, picture.height));
        let changes = self.doc.marks().count();
        if changes > 0 {
            words.push_str(&format!(", {changes} {}", if changes == 1 { "change" } else { "changes" }));
        }
        words.push_str(if self.doc.dirty() { ", not saved. " } else { ". " });
        words.push_str(&self.tool_words());
        words.push_str(". ");
        if let Some(now) = self.now_words() {
            words.push_str(&now);
            words.push(' ');
        }
        words.push_str(self.keys_words());
        words.push_str(" Tab for the toolbar, Escape closes.");
        words
    }

    fn tool_words(&self) -> String {
        let tool = self.prefs.tool;
        match self.style() {
            Some(style) => format!("{}, {}, {} pixels", tool.name(), COLOURS[style.colour].1.to_ascii_lowercase(), style.width),
            None if tool == Tool::Blur => format!("Blur, {}", if self.prefs.solid { "black box" } else { "pixelate" }),
            None => tool.name().into(),
        }
    }

    /// What is being drawn or adjusted, in words.
    fn now_words(&self) -> Option<String> {
        if let Some(r) = self.crop {
            return Some(format!("Crop to {} by {} pixels at {}, {}.", r.width(), r.height(), r.left, r.top));
        }
        if let Some(p) = self.pen.filter(|_| matches!(self.prefs.tool, Tool::Pen | Tool::Highlighter)) {
            return Some(format!("{} at {}, {}, {}.", self.prefs.tool.name(), p.0, p.1, if self.pen_down { "drawing" } else { "lifted" }));
        }
        if !self.selected {
            return None;
        }
        match self.doc.last()? {
            Mark::Arrow { from, to, .. } => Some(format!("Arrow from {}, {} to {}, {}.", from.0, from.1, to.0, to.1)),
            Mark::Rectangle { rect, .. } => Some(format!("Rectangle {} by {} pixels at {}, {}.", rect.width(), rect.height(), rect.left, rect.top)),
            Mark::Blur { rect, .. } => Some(format!("Blur {} by {} pixels at {}, {}.", rect.width(), rect.height(), rect.left, rect.top)),
            _ => None,
        }
    }

    fn keys_words(&self) -> &'static str {
        match (self.prefs.tool, self.adjustable().is_some() && self.crop.is_none()) {
            (Tool::Pen | Tool::Highlighter, _) if self.pen_down => "The arrow keys draw, Enter lifts the pen.",
            (Tool::Pen | Tool::Highlighter, _) => "Drag to draw, or press Enter to put the pen down and the arrow keys to draw.",
            (Tool::Crop, _) => "The arrow keys move it, Shift and the arrow keys size it, Alt and the arrow keys move its top left corner, Enter applies it.",
            (_, true) => "The arrow keys move it, Shift and the arrow keys move its end, Alt and the arrow keys its start, Enter keeps it, Delete removes it.",
            (Tool::Arrow, false) => "Drag to draw an arrow, or press an arrow key for one to move with the keys.",
            (Tool::Rectangle, false) => "Drag to draw a rectangle, or press an arrow key for one to move with the keys.",
            (_, false) => "Drag over what to hide, or press an arrow key for an area to move with the keys. B again: pixelate or black box.",
        }
    }

    /// The line under the picture: what just happened, else the keys.
    pub fn hint(&self) -> String {
        if let Some(message) = &self.message {
            return message.clone();
        }
        match (self.prefs.tool, self.adjustable().is_some() && self.crop.is_none()) {
            (Tool::Pen | Tool::Highlighter, _) if self.pen_down => "Arrows draw · Enter lifts the pen · Esc cancels".into(),
            (Tool::Pen | Tool::Highlighter, _) => "Drag to draw (Shift: straight) · Enter: pen down, arrows draw · 1-6 colour · [ ] width".into(),
            (Tool::Crop, _) => "Drag the handles · arrows move · Shift+arrows size · Alt+arrows top left · Enter applies · Esc resets".into(),
            (_, true) => "Drag the handles · arrows move · Shift+arrows end · Alt+arrows start · Enter keeps · Delete removes".into(),
            (Tool::Blur, false) => "Drag over what to hide: pixelated for good · B: pixelate or black box · arrows for the keys".into(),
            (_, false) => "Drag to draw (Shift: 45° or square) · arrows for the keys · 1-6 colour · [ ] width".into(),
        }
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub fn paint(&self, p: &mut Painter<'_>, active: bool) {
        let s = self.scale;
        let r = self.rect;
        theme::rounded_box(p, r, s.px(8), panel::FACE, if active { theme::ACCENT } else { theme::BORDER });
        let cap = self.caption_rect();
        let items = self.items();
        let close_left = items.iter().find(|i| i.id == Part::Close).map_or(cap.right, |i| i.rect.left);
        let title = panel::fit(&self.title(), close_left - cap.left - s.px(20), true, TEXT, s);
        panel::text_in(p, cap, cap.left + s.px(12), &title, if active { theme::TEXT } else { panel::DIM }, true, s);
        // The picture, in its well.
        let canvas = self.canvas();
        p.fill(canvas, theme::WELL);
        self.paint_picture(p);
        self.paint_adjust(p);
        // The parts.
        for item in &items {
            if self.asking {
                break;
            }
            self.paint_item(p, item);
        }
        // The hint, and the picture's size, under it.
        let row = self.bottom_row();
        let first_action = items.iter().filter(|i| i.id == Part::Copy).map(|i| i.rect.left).next().unwrap_or(row.right);
        let picture = self.doc.picture();
        let size = format!("{} \u{d7} {}  {} %", picture.width, picture.height, self.zoom());
        let size_w = panel::width(&size, false, TEXT, s);
        let hint_room = first_action - row.left - s.px(PAD * 3) - size_w - s.px(16);
        panel::text_in(p, row, row.left + s.px(PAD + 4), &panel::fit(&self.hint(), hint_room, false, TEXT, s), if self.message.is_some() { theme::TEXT } else { panel::DIM }, false, s);
        panel::text_in(p, row, first_action - s.px(16) - size_w, &size, panel::DIM, false, s);
        if self.asking {
            self.paint_ask(p, &items);
        }
        if let Some(item) = self.focus.ring.then(|| self.focus.item(&items)).flatten() {
            panel::ring(p, item.rect, s);
        } else if self.canvas_ring && self.focus.id.is_none() && active && !self.asking {
            panel::ring(p, canvas.inflate(-s.px(3) - 1, -s.px(3) - 1), s);
        }
    }

    fn paint_item(&self, p: &mut Painter<'_>, item: &Item<Part>) {
        let s = self.scale;
        let hot = self.hot == Some(item.id);
        match item.id {
            Part::Close => super::banner::paint_close(p, item.rect, hot, s),
            Part::Colour(i) => {
                let colour = COLOURS[i as usize].0;
                let on = self.style().is_some_and(|st| st.colour == i as usize);
                if on {
                    p.fill(item.rect.inflate(s.px(3), s.px(3)), theme::ACCENT);
                }
                p.fill(item.rect, colour);
                p.outline(item.rect, if hot { 0xFFFFFF } else { theme::BORDER });
            }
            Part::Width => panel::text_in(p, item.rect, item.rect.left + s.px(4), &item.name, theme::TEXT, false, s),
            Part::Thinner | Part::Thicker => {
                panel::face(p, item.rect, false, hot && item.enabled, s);
                let colour = if item.enabled { theme::TEXT } else { theme::TEXT_DISABLED };
                let (cx, cy) = (item.rect.left + item.rect.width() / 2, item.rect.top + item.rect.height() / 2);
                let arm = s.px(5);
                let thick = s.px(1).max(1);
                p.fill(Rect::new(cx - arm, cy - thick / 2, cx + arm + 1, cy - thick / 2 + thick), colour);
                if item.id == Part::Thicker {
                    p.fill(Rect::new(cx - thick / 2, cy - arm, cx - thick / 2 + thick, cy + arm + 1), colour);
                }
            }
            _ => {
                let on = matches!(item.id, Part::Tool(t) if t == self.prefs.tool);
                panel::face(p, item.rect, on, hot && item.enabled, s);
                let (label, key) = self.label(item.id);
                let tier = if matches!(item.id, Part::Tool(_)) { self.tier() } else { self.tier().min(1) };
                let colour = if !item.enabled { theme::TEXT_DISABLED } else if on { panel::ON_TEXT } else { theme::TEXT };
                let shown = if tier == 2 { key.clone() } else { label.clone() };
                let mut x = item.rect.left + s.px(10);
                panel::text_in(p, item.rect, x, &shown, colour, false, s);
                if tier == 0 {
                    x += panel::width(&shown, false, TEXT, s) + s.px(8);
                    panel::text_in(p, item.rect, x, &key, if on { 0xD8E4FF } else { panel::DIM }, false, s);
                }
            }
        }
    }

    /// A button's label and its key.
    fn label(&self, part: Part) -> (String, String) {
        match part {
            Part::Tool(t) => (t.name().into(), t.letter().to_string()),
            Part::Undo => ("Undo".into(), "Ctrl+Z".into()),
            Part::Redo => ("Redo".into(), "Ctrl+Y".into()),
            Part::BlurStyle => ((if self.prefs.solid { "Black box" } else { "Pixelate" }).into(), "B".into()),
            Part::ApplyCrop => ("Apply crop".into(), "Enter".into()),
            Part::Copy => ("Copy".into(), "Ctrl+C".into()),
            Part::Save => ("Save".into(), "Ctrl+S".into()),
            Part::SaveAs => ("Save as...".into(), "Ctrl+Shift+S".into()),
            Part::Ask(Answer::Save) => ("Save".into(), "S".into()),
            Part::Ask(Answer::Discard) => ("Don't save".into(), "N".into()),
            Part::Ask(Answer::Cancel) => ("Cancel".into(), "Esc".into()),
            _ => (String::new(), String::new()),
        }
    }

    /// The picture, fitted: each pixel of the view the average of those
    /// it covers; what is being drawn over it.
    fn paint_picture(&self, p: &mut Painter<'_>) {
        let drawn;
        let picture = match &self.live {
            Some(mark) => {
                let mut copy = self.doc.picture().clone();
                mark.apply(&mut copy);
                drawn = copy;
                &drawn
            }
            None => self.doc.picture(),
        };
        let view = self.view();
        let (sw, sh) = (picture.width, picture.height);
        let (vw, vh) = (view.width(), view.height());
        let crop = self.crop.filter(|c| *c != self.bounds());
        for vy in 0..vh {
            let y0 = (vy as i64 * sh as i64 / vh as i64) as i32;
            let y1 = (((vy + 1) as i64 * sh as i64 / vh as i64) as i32).max(y0 + 1).min(sh);
            for vx in 0..vw {
                let x0 = (vx as i64 * sw as i64 / vw as i64) as i32;
                let x1 = (((vx + 1) as i64 * sw as i64 / vw as i64) as i32).max(x0 + 1).min(sw);
                let colour = if x1 - x0 == 1 && y1 - y0 == 1 {
                    picture.pixels[(y0 * sw + x0) as usize]
                } else {
                    let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
                    for y in y0..y1 {
                        for x in x0..x1 {
                            let c = picture.pixels[(y * sw + x) as usize];
                            r += c >> 16 & 0xFF;
                            g += c >> 8 & 0xFF;
                            b += c & 0xFF;
                            n += 1;
                        }
                    }
                    (r / n) << 16 | (g / n) << 8 | b / n
                };
                // Outside a crop being chosen: dimmed, as the overlay.
                let colour = if crop.is_some_and(|c| !c.contains(x0, y0)) { super::capture::dim(colour) } else { colour };
                p.pixel(view.left + vx, view.top + vy, colour);
            }
        }
        p.outline(view.inflate(1, 1), theme::BORDER);
    }

    /// The handles of what can be adjusted, and the keyboard's pen.
    fn paint_adjust(&self, p: &mut Painter<'_>) {
        let s = self.scale;
        let h = s.px(HANDLE);
        let handle = |p: &mut Painter<'_>, (x, y): (i32, i32)| {
            let square = Rect::new(x - h, y - h, x + h + 1, y + h + 1);
            p.fill(square, theme::ACCENT);
            p.outline(square, 0xFFFFFF);
        };
        match self.adjustable() {
            Some(Geometry::Box(r)) => {
                let (l, t) = self.to_screen((r.left, r.top));
                let (rr, b) = self.to_screen((r.right, r.bottom));
                let screen = Rect::new(l, t, rr.max(l + 1), b.max(t + 1));
                p.outline(screen.inflate(1, 1), 0xFFFFFF);
                p.outline(screen.inflate(2, 2), 0x000000);
                for at in super::capture::handles(screen) {
                    handle(p, at);
                }
            }
            Some(Geometry::Line(a, b)) => {
                for end in [a, b] {
                    let (x, y) = self.to_screen(end);
                    handle(p, (x, y));
                }
            }
            None => {}
        }
        if let Some(pen) = self.pen.filter(|_| matches!(self.prefs.tool, Tool::Pen | Tool::Highlighter)) {
            let (x, y) = self.to_screen(pen);
            let arm = s.px(8);
            for (colour, d) in [(0x000000, 1), (0xFFFFFF, 0)] {
                p.fill(Rect::new(x - arm, y - d, x + arm + 1, y + 1 + d), colour);
                p.fill(Rect::new(x - d, y - arm, x + 1 + d, y + arm + 1), colour);
            }
        }
    }

    fn paint_ask(&self, p: &mut Painter<'_>, items: &[Item<Part>]) {
        let s = self.scale;
        let ask = self.ask_rect();
        theme::rounded_box(p, ask, s.px(8), panel::FACE, theme::ACCENT);
        panel::text(p, ask.left + s.px(PAD * 2), ask.top + s.px(PAD * 2), &panel::fit(&self.ask_text(), ask.width() - s.px(PAD * 4), true, TEXT, s), theme::TEXT, true, TEXT, s);
        for item in items {
            let on = item.id == Part::Ask(Answer::Save);
            panel::face(p, item.rect, on, self.hot == Some(item.id), s);
            let (label, key) = self.label(item.id);
            let x = item.rect.left + s.px(10);
            panel::text_in(p, item.rect, x, &label, if on { panel::ON_TEXT } else { theme::TEXT }, false, s);
            panel::text_in(p, item.rect, x + panel::width(&label, false, TEXT, s) + s.px(8), &key, if on { 0xD8E4FF } else { panel::DIM }, false, s);
        }
    }
}

/// A button `label` wide with its `key` (tier 0), without it (1), or
/// only the key (2).
fn button_width(label: &str, key: &str, tier: u8, s: Scale) -> i32 {
    match tier {
        0 => panel::width(label, false, TEXT, s) + s.px(8) + panel::width(key, false, TEXT, s) + s.px(20),
        1 => panel::width(label, false, TEXT, s) + s.px(20),
        _ => panel::width(key, false, TEXT, s).max(s.px(12)) + s.px(20),
    }
}

/// The window on a screen of `screen` (a taskbar `taskbar` tall): as
/// large as fits up to 1000 by 720 at 100 %, in the middle.
pub fn window_rect(screen: (i32, i32), taskbar: i32, scale: Scale) -> Rect {
    let m = scale.px(MARGIN);
    let work = screen.1 - taskbar;
    let w = (screen.0 - 2 * m).min(scale.px(1000)).max(scale.px(320).min(screen.0));
    let h = (work - 2 * m).min(scale.px(720)).max(scale.px(240).min(work));
    Rect::sized((screen.0 - w) / 2, ((work - h) / 2).max(0), w, h)
}

fn grip_shape(grip: Grip) -> Shape {
    match grip {
        Grip::Body => Shape::SizeAll,
        Grip::Start | Grip::End => Shape::Cross,
        Grip::Edges(edges) => super::capture::edge_shape(edges),
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    const WHITE: Rgb = 0xFFFFFF;

    fn plain(w: i32, h: i32, colour: Rgb) -> Surface {
        let mut s = Surface::new(w, h, 32);
        s.pixels.fill(colour);
        s
    }

    /// Each pixel a colour of its own.
    fn varied(w: i32, h: i32) -> Surface {
        let mut s = Surface::new(w, h, 32);
        for y in 0..h {
            for x in 0..w {
                s.pixels[(y * w + x) as usize] = ((x * 7 & 0xFF) as u32) << 16 | ((y * 5 & 0xFF) as u32) << 8 | ((x + y) & 0xFF) as u32;
            }
        }
        s
    }

    fn at(s: &Surface, x: i32, y: i32) -> Rgb {
        s.pixels[(y * s.width + x) as usize]
    }

    fn mods(shift: bool, ctrl: bool, alt: bool) -> Mods {
        Mods { shift, ctrl, alt, ..Mods::default() }
    }

    fn none() -> Mods {
        Mods::default()
    }

    /// An editor over a 400x300 picture on a 1024x768 screen: shown at
    /// its own size (the canvas is larger).
    fn editor(picture: Surface) -> Editor {
        Editor::new(picture, "C:\\Pictures\\Screenshots\\Screenshot 2026-12-17 101530.png", Prefs::default(), (1024, 768), 28, Scale::NORMAL)
    }

    fn centre(r: Rect) -> (i32, i32) {
        (r.left + r.width() / 2, r.top + r.height() / 2)
    }

    fn item(e: &Editor, part: Part) -> Item<Part> {
        e.items().into_iter().find(|i| i.id == part).unwrap_or_else(|| panic!("{part:?} is there"))
    }

    fn click(e: &mut Editor, part: Part) -> Outcome {
        let (x, y) = centre(item(e, part).rect);
        e.pointer_move(x, y);
        let o = e.pointer_down(x, y, true);
        e.pointer_up(x, y);
        o
    }

    /// A drag on the screen from the picture's pixel `a` to `b`.
    fn drag(e: &mut Editor, a: Point, b: Point) {
        let (x0, y0) = e.to_screen(a);
        let (x1, y1) = e.to_screen(b);
        e.pointer_down(x0, y0, true);
        e.pointer_move((x0 + x1) / 2, (y0 + y1) / 2);
        e.pointer_move(x1, y1);
        e.pointer_up(x1, y1);
    }

    #[test]
    fn prefs_are_kept_as_text_and_read_back() {
        let mut prefs = Prefs::default();
        assert_eq!(prefs.to_text(), "tool=pen;pen=0/4;highlighter=1/16;arrow=0/4;rectangle=0/4;blur=pixelate");
        prefs.tool = Tool::Arrow;
        prefs.styles[2] = Style { colour: 3, width: 8 };
        prefs.solid = true;
        assert_eq!(Prefs::parse(&prefs.to_text()), prefs);
        // Crop is never the tool a window opens with; what is not offered
        // is the default.
        assert_eq!(Prefs::parse("tool=crop;pen=9/4;arrow=1/7").tool, Tool::Pen);
        assert_eq!(Prefs::parse("tool=crop;pen=9/4;arrow=1/7"), Prefs::default());
    }

    #[test]
    fn the_pen_draws_a_continuous_round_line_its_width_at_the_users_scale() {
        // Two points far apart: no gaps between them.
        let mut image = plain(100, 40, WHITE);
        Mark::Stroke { points: vec![(10, 20), (90, 20)], colour: 0xFF0000, width: 4, highlight: false }.apply(&mut image);
        for x in 10..=90 {
            assert_eq!(at(&image, x, 20), 0xFF0000, "covered at {x}");
            assert_eq!(at(&image, x, 19), 0xFF0000);
        }
        assert_eq!(at(&image, 50, 25), WHITE, "4 wide, no more");
        assert_eq!(at(&image, 50, 15), WHITE);
        // Round ends: the corner of the square end is not drawn.
        assert_eq!(at(&image, 7, 17), WHITE);
        // A click is a dot.
        let mut image = plain(20, 20, WHITE);
        Mark::Stroke { points: vec![(10, 10)], colour: 0, width: 4, highlight: false }.apply(&mut image);
        assert_eq!(at(&image, 10, 10), 0);
        assert_eq!(at(&image, 15, 10), WHITE);
        // Smoothed through the middles: a corner is rounded, the ends kept.
        let path = smooth(&[(0, 0), (20, 0), (20, 20)]);
        assert_eq!((path[0], *path.last().unwrap()), ((0.5, 0.5), (20.5, 20.5)));
        assert!(path.iter().all(|&(x, y)| !(x > 19.0 && y < 2.0)), "the corner is cut: {path:?}");
        // The editor draws with the width at the user's scale.
        let mut e = Editor::new(plain(200, 100, WHITE), "x.png", Prefs::default(), (1024, 768), 28, Scale(200));
        drag(&mut e, (20, 50), (180, 50));
        let Some(Mark::Stroke { width, .. }) = e.doc.last() else { panic!("a line") };
        assert_eq!(*width, 8, "4 px at 200 %");
    }

    #[test]
    fn the_highlighter_multiplies_so_text_stays_dark_and_a_stroke_over_itself_does_not_darken() {
        let mut image = plain(60, 20, WHITE);
        // Black "text" and a grey.
        image.pixels[(10 * 60 + 20) as usize] = 0x000000;
        image.pixels[(10 * 60 + 30) as usize] = 0x808080;
        let yellow = COLOURS[1].0;
        // Over itself: there and back.
        Mark::Stroke { points: vec![(5, 10), (50, 10), (5, 10)], colour: yellow, width: 8, highlight: true }.apply(&mut image);
        assert_eq!(at(&image, 10, 10), yellow, "white paper turns yellow, once");
        assert_eq!(at(&image, 20, 10), 0x000000, "black text stays black");
        assert_eq!(at(&image, 30, 10), multiply_rgb(0x808080, yellow));
        assert_eq!(multiply_rgb(0x808080, WHITE), 0x808080);
    }

    #[test]
    fn an_arrow_has_its_line_and_a_head_at_its_end() {
        let mut image = plain(120, 60, WHITE);
        Mark::Arrow { from: (10, 30), to: (110, 30), colour: 0x0000FF, width: 4 }.apply(&mut image);
        assert_eq!(at(&image, 30, 30), 0x0000FF, "the line");
        assert_eq!(at(&image, 30, 37), WHITE, "only the line there");
        // The head: wider than the line near its end, pointed at it.
        let head_rows = (0..60).filter(|&y| at(&image, 100, y) == 0x0000FF).count();
        assert!(head_rows >= 10, "the head is wide: {head_rows}");
        assert_eq!(at(&image, 108, 30), 0x0000FF, "up to its tip");
        assert_eq!(at(&image, 113, 30), WHITE, "nothing past it");
        // At 45° with Shift; along an axis when nearly so.
        assert_eq!(constrain_line((0, 0), (40, 37)), (38, 38));
        assert_eq!(constrain_line((0, 0), (40, 5)), (40, 0));
        assert_eq!(constrain_line((0, 0), (-3, -40)), (0, -40));
    }

    #[test]
    fn a_rectangle_is_an_outline_inside_its_box() {
        let mut image = plain(50, 50, WHITE);
        Mark::Rectangle { rect: Rect::new(10, 10, 40, 30), colour: 0x00FF00, width: 3 }.apply(&mut image);
        assert_eq!(at(&image, 10, 10), 0x00FF00);
        assert_eq!(at(&image, 12, 20), 0x00FF00);
        assert_eq!(at(&image, 13, 20), WHITE, "3 wide");
        assert_eq!(at(&image, 39, 29), 0x00FF00);
        assert_eq!(at(&image, 40, 30), WHITE, "inside its box");
        assert_eq!(at(&image, 25, 20), WHITE, "not filled");
        // Shift: a square.
        assert_eq!(box_of((10, 10), (30, 15), true), Rect::new(10, 10, 31, 31));
        assert_eq!(box_of((30, 30), (10, 25), true), Rect::new(10, 10, 31, 31));
    }

    #[test]
    fn blur_destroys_what_was_under_it_in_large_coarse_blocks_or_blacks_it_out() {
        let mut a = varied(64, 64);
        let rect = Rect::new(8, 8, 40, 24);
        Mark::Blur { rect, solid: false, block: 16 }.apply(&mut a);
        // Every block is one colour, every channel a multiple of 32.
        for (bx, by) in [(8, 8), (24, 8)] {
            let c = at(&a, bx, by);
            for y in by..by + 16 {
                for x in bx..bx + 16 {
                    assert_eq!(at(&a, x, y), c);
                }
            }
            for shift in [0, 8, 16] {
                let v = c >> shift & 0xFF;
                assert!(v % 32 == 0 || v == 255, "{c:06x}");
            }
        }
        // Outside it, nothing changed.
        assert_eq!(at(&a, 7, 8), at(&varied(64, 64), 7, 8));
        assert_eq!(at(&a, 40, 8), at(&varied(64, 64), 40, 8));
        // The pixels moved about inside a block: the same picture comes
        // out, so nothing of their order (the text) is left.
        let mut b = varied(64, 64);
        for y in 8..24 {
            let row = (y * 64) as usize;
            b.pixels[row + 8..row + 24].reverse();
            b.pixels[row + 24..row + 40].reverse();
        }
        let mut swapped = b.clone();
        for y in 0..8 {
            let (top, bottom) = ((8 + y) * 64, (23 - y) * 64);
            for x in 8..40 {
                swapped.pixels.swap((top + x) as usize, (bottom + x) as usize);
            }
        }
        Mark::Blur { rect, solid: false, block: 16 }.apply(&mut swapped);
        assert_eq!(swapped.pixels[(8 * 64) as usize..(24 * 64) as usize], a.pixels[(8 * 64) as usize..(24 * 64) as usize]);
        // Black box: black.
        let mut c = varied(64, 64);
        Mark::Blur { rect, solid: true, block: 16 }.apply(&mut c);
        assert!((8..24).all(|y| (8..40).all(|x| at(&c, x, y) == 0)));
        // The editor's blocks are 16 px at the user's scale at least, and
        // larger for a large area.
        let e = editor(varied(400, 300));
        assert_eq!(e.block(Rect::sized(0, 0, 100, 20)), 16);
        assert_eq!(e.block(Rect::sized(0, 0, 200, 120)), 30);
        let e = Editor::new(varied(400, 300), "x.png", Prefs::default(), (2048, 1536), 56, Scale(200));
        assert_eq!(e.block(Rect::sized(0, 0, 100, 20)), 32);
    }

    #[test]
    fn crop_has_handles_and_is_applied_and_undone_as_one_change() {
        let mut e = editor(varied(400, 300));
        let original = e.doc.picture().clone();
        assert_eq!(click(&mut e, Part::Tool(Tool::Crop)), Outcome::Redraw);
        assert_eq!(e.crop, Some(Rect::new(0, 0, 400, 300)), "the whole picture, its handles at the edges");
        // The top-left handle dragged in, the bottom-right one too.
        let (x, y) = e.to_screen((0, 0));
        assert_eq!(e.cursor(x, y), Shape::SizeNwse);
        e.pointer_down(x, y, true);
        let (x1, y1) = e.to_screen((50, 40));
        e.pointer_up(x1, y1);
        assert_eq!(e.crop, Some(Rect::new(50, 40, 400, 300)));
        let (x, y) = e.to_screen((399, 299));
        e.pointer_down(x, y, true);
        let (x1, y1) = e.to_screen((249, 199));
        e.pointer_up(x1, y1);
        assert_eq!(e.crop, Some(Rect::new(50, 40, 250, 200)));
        // Dragged by its inside, it moves.
        let (x, y) = e.to_screen((150, 120));
        assert_eq!(e.cursor(x, y), Shape::SizeAll);
        e.pointer_down(x, y, true);
        let (x1, y1) = e.to_screen((160, 125));
        e.pointer_up(x1, y1);
        assert_eq!(e.crop, Some(Rect::new(60, 45, 260, 205)));
        // Not applied yet: the picture is whole, the rest shown dimmed.
        assert_eq!(e.doc.picture().width, 400);
        assert!(!e.doc.dirty());
        assert_eq!(click(&mut e, Part::ApplyCrop), Outcome::Redraw);
        assert_eq!((e.doc.picture().width, e.doc.picture().height), (200, 160));
        assert_eq!(at(e.doc.picture(), 0, 0), at(&original, 60, 45));
        assert_eq!(e.tool(), Tool::Pen, "back to the tool before");
        assert!(e.doc.dirty());
        e.undo();
        assert_eq!(e.doc.picture().pixels, original.pixels);
        e.redo();
        assert_eq!(e.doc.picture().width, 200);
        // From the keyboard: Shift+arrows size from the bottom right,
        // Alt+arrows from the top left, the arrows move it, Enter applies.
        let mut e = editor(varied(400, 300));
        e.key(Key::Char('c'), none());
        e.key(Key::Left, mods(true, true, false));
        e.key(Key::Up, mods(true, false, false));
        e.key(Key::Right, mods(false, true, true));
        assert_eq!(e.crop, Some(Rect::new(10, 0, 390, 299)));
        e.key(Key::Left, none());
        assert_eq!(e.crop, Some(Rect::new(9, 0, 389, 299)));
        // Esc puts it back, then leaves Crop.
        e.key(Key::Escape, none());
        assert_eq!(e.crop, Some(Rect::new(0, 0, 400, 300)));
        e.key(Key::Escape, none());
        assert_eq!((e.crop, e.tool()), (None, Tool::Pen));
        e.key(Key::Char('c'), none());
        e.key(Key::Left, mods(true, false, false));
        assert_eq!(e.key(Key::Enter, none()), Outcome::Redraw);
        assert_eq!(e.doc.picture().width, 399);
        // Another tool applies a crop chosen.
        e.key(Key::Char('c'), none());
        e.key(Key::Up, mods(true, false, false));
        e.key(Key::Char('a'), none());
        assert_eq!((e.doc.picture().height, e.tool()), (299, Tool::Arrow));
    }

    #[test]
    fn a_shape_just_drawn_keeps_its_handles_and_the_mouse_and_keys_adjust_it_as_one_change() {
        let mut e = editor(plain(400, 300, WHITE));
        e.key(Key::Char('a'), none());
        drag(&mut e, (50, 50), (150, 100));
        assert_eq!(e.doc.last(), Some(&Mark::Arrow { from: (50, 50), to: (150, 100), colour: COLOURS[0].0, width: 4 }));
        assert!(e.selected && e.doc.dirty());
        // In the picture at once (what is copied is what is shown).
        assert_ne!(at(e.doc.picture(), 100, 75), WHITE);
        // Its end dragged.
        let (x, y) = e.to_screen((150, 100));
        assert_eq!(e.cursor(x, y), Shape::Cross);
        e.pointer_down(x, y, true);
        let (x1, y1) = e.to_screen((200, 120));
        e.pointer_up(x1, y1);
        assert_eq!(e.adjustable(), Some(Geometry::Line((50, 50), (200, 120))));
        // The keys move it, Shift its end, Alt its start.
        e.key(Key::Right, none());
        e.key(Key::Down, mods(false, true, false));
        assert_eq!(e.adjustable(), Some(Geometry::Line((51, 60), (201, 130))));
        e.key(Key::Left, mods(true, false, false));
        e.key(Key::Up, mods(false, false, true));
        assert_eq!(e.adjustable(), Some(Geometry::Line((51, 59), (200, 130))));
        // A colour and a width picked change it.
        e.key(Key::Char('4'), none());
        e.key(Key::Char(']'), none());
        assert_eq!(e.doc.last(), Some(&Mark::Arrow { from: (51, 59), to: (200, 130), colour: COLOURS[3].0, width: 8 }));
        // One change, undone at once.
        assert_eq!(e.doc.marks().count(), 1);
        e.undo();
        assert_eq!(e.doc.picture().pixels, plain(400, 300, WHITE).pixels);
        assert!(!e.doc.dirty());
        // A click (no drag) draws nothing.
        let mut e = editor(plain(400, 300, WHITE));
        e.key(Key::Char('r'), none());
        let (x, y) = e.to_screen((10, 10));
        e.pointer_down(x, y, true);
        e.pointer_up(x + 1, y);
        assert_eq!(e.doc.marks().count(), 0);
        // Shift draws a square; drawing another lets the first go.
        e.set_mods(mods(true, false, false));
        drag(&mut e, (10, 10), (60, 30));
        e.set_mods(none());
        assert_eq!(e.adjustable(), Some(Geometry::Box(Rect::new(10, 10, 61, 61))));
        drag(&mut e, (200, 200), (250, 250));
        assert_eq!(e.doc.marks().count(), 2);
        // Delete removes the one just drawn (and Ctrl+Y brings it back).
        e.key(Key::Delete, none());
        assert_eq!(e.doc.marks().count(), 1);
        e.key(Key::Char('y'), mods(false, true, false));
        assert_eq!(e.doc.marks().count(), 2);
    }

    #[test]
    fn the_keyboard_alone_draws_with_the_pen_and_makes_and_keeps_shapes() {
        let mut e = editor(plain(400, 300, WHITE));
        assert_eq!(e.tool(), Tool::Pen);
        // The arrows move the pen (lifted) from the middle.
        e.key(Key::Right, mods(false, true, false));
        assert_eq!((e.pen, e.pen_down), (Some((210, 150)), false));
        // Enter puts it down, the arrows draw, Enter lifts it.
        e.key(Key::Enter, none());
        for _ in 0..3 {
            e.key(Key::Right, mods(false, true, false));
        }
        e.key(Key::Down, mods(false, true, false));
        assert_eq!(e.doc.marks().count(), 0, "drawing, not yet in");
        e.key(Key::Enter, none());
        assert_eq!(e.doc.last(), Some(&Mark::Stroke { points: vec![(210, 150), (220, 150), (230, 150), (240, 150), (240, 160)], colour: COLOURS[0].0, width: 4, highlight: false }));
        assert_eq!(at(e.doc.picture(), 225, 150), COLOURS[0].0);
        // Esc while drawing lets the line go.
        e.key(Key::Enter, none());
        e.key(Key::Left, none());
        e.key(Key::Escape, none());
        assert_eq!((e.doc.marks().count(), e.pen_down), (1, false));
        // A rectangle: the first arrow makes one in the middle, the keys
        // move and size it, Enter keeps it, the next arrow makes another.
        e.key(Key::Char('r'), none());
        e.key(Key::Down, none());
        assert_eq!(e.adjustable(), Some(Geometry::Box(Rect::new(100, 75, 300, 225))));
        e.key(Key::Down, none());
        e.key(Key::Right, mods(true, false, false));
        assert_eq!(e.adjustable(), Some(Geometry::Box(Rect::new(100, 76, 301, 226))));
        e.key(Key::Enter, none());
        assert_eq!(e.adjustable(), None);
        e.key(Key::Up, none());
        assert_eq!(e.doc.marks().count(), 3);
        // Blur from the keyboard; B again: a black box.
        e.key(Key::Enter, none());
        e.key(Key::Char('b'), none());
        e.key(Key::Enter, none());
        e.key(Key::Char('b'), none());
        assert!(matches!(e.doc.last(), Some(Mark::Blur { solid: true, .. })));
        assert_eq!(at(e.doc.picture(), 150, 100), 0);
    }

    #[test]
    fn undo_and_redo_take_back_every_change_and_saving_is_remembered() {
        let mut e = editor(varied(200, 100));
        let original = e.doc.picture().clone();
        drag(&mut e, (10, 10), (100, 50));
        e.key(Key::Char('h'), none());
        drag(&mut e, (10, 80), (150, 80));
        e.key(Key::Char('b'), none());
        drag(&mut e, (120, 10), (190, 40));
        e.key(Key::Char('c'), none());
        e.key(Key::Left, mods(true, true, false));
        e.key(Key::Enter, none());
        assert_eq!(e.doc.marks().map(Mark::name).collect::<Vec<_>>(), ["pen line", "highlight", "blur", "crop"]);
        let done = e.doc.picture().clone();
        for _ in 0..4 {
            e.key(Key::Char('z'), mods(false, true, false));
        }
        assert_eq!(e.doc.picture().pixels, original.pixels, "every change undone, the blur too");
        assert_eq!(e.message.as_deref(), Some("Undone: pen line."));
        assert_eq!(e.key(Key::Char('z'), mods(false, true, false)), Outcome::Redraw);
        assert_eq!(e.message.as_deref(), Some("Nothing to undo."));
        for _ in 0..3 {
            e.key(Key::Char('y'), mods(false, true, false));
        }
        e.key(Key::Char('z'), mods(true, true, false));
        assert_eq!(e.doc.picture().pixels, done.pixels, "Ctrl+Y and Ctrl+Shift+Z redo");
        // Saved, then a change, then undone back to the save: unchanged.
        e.saved(None);
        assert!(!e.doc.dirty() && e.title() == "Screenshot 2026-12-17 101530.png - Markup");
        e.undo();
        assert!(e.doc.dirty() && e.title().starts_with('*'));
        e.redo();
        assert!(!e.doc.dirty());
        // A new change after an undo: redo has nothing.
        e.undo();
        e.key(Key::Char('p'), none());
        drag(&mut e, (1, 1), (5, 5));
        assert!(!e.doc.can_redo());
    }

    #[test]
    fn copy_save_and_save_as_take_what_is_being_drawn_and_closing_with_changes_asks() {
        let mut e = editor(plain(200, 100, WHITE));
        assert_eq!(e.key(Key::Escape, none()), Outcome::Close, "nothing changed: closes at once");
        // A line being drawn from the keyboard, a crop chosen: Copy takes
        // them.
        e.key(Key::Enter, none());
        e.key(Key::Right, mods(false, true, false));
        assert_eq!(e.key(Key::Char('c'), mods(false, true, false)), Outcome::Copy);
        assert_eq!(e.doc.marks().count(), 1);
        assert_eq!(e.finished().width, 200);
        assert_eq!(e.key(Key::Char('s'), mods(false, true, false)), Outcome::Save);
        assert_eq!(e.key(Key::Char('S'), mods(true, true, false)), Outcome::SaveAs);
        assert_eq!(click(&mut e, Part::Copy), Outcome::Copy);
        assert_eq!(e.hint(), "Copied to the clipboard.");
        // Esc with changes: asked; Esc goes back, N closes, S saves then
        // closes.
        assert_eq!(e.key(Key::Escape, none()), Outcome::Redraw);
        assert!(e.asking);
        assert_eq!(e.spoken(), "Save the changes to Screenshot 2026-12-17 101530.png? Save, button, shortcut S. S saves, N closes without saving, Escape goes back.");
        assert_eq!(e.key(Key::Escape, none()), Outcome::Redraw);
        assert!(!e.asking);
        e.request_close();
        assert_eq!(e.key(Key::Char('n'), none()), Outcome::Close);
        e.request_close();
        assert_eq!(e.key(Key::Enter, none()), Outcome::Save);
        assert!(e.closing);
        // By the mouse: the ×, then Don't save.
        let mut e = editor(plain(200, 100, WHITE));
        drag(&mut e, (10, 10), (50, 50));
        assert_eq!(click(&mut e, Part::Close), Outcome::Redraw);
        assert_eq!(click(&mut e, Part::Ask(Answer::Discard)), Outcome::Close);
    }

    #[test]
    fn the_picture_fits_the_window_never_larger_and_the_pointer_maps_to_its_pixels() {
        // Small: at its own size.
        let e = editor(plain(400, 300, WHITE));
        assert_eq!((e.view().width(), e.view().height(), e.zoom()), (400, 300, 100));
        assert_eq!(e.to_picture(e.view().left + 10, e.view().top + 20), (10, 20));
        // Large: fitted, its shape kept; the pointer maps back.
        let e = editor(plain(2000, 1000, WHITE));
        let v = e.view();
        assert!(v.width() <= e.canvas().width() && (v.width() * 1000 - v.height() * 2000).abs() <= 2000, "{v:?}");
        assert!(e.zoom() < 100);
        let (x, y) = e.to_screen((1000, 500));
        let back = e.to_picture(x, y);
        assert!((back.0 - 1000).abs() <= 3 && (back.1 - 500).abs() <= 3, "{back:?}");
        // At 200 % the window and its parts are twice as large; a drag of
        // a few pixels is still a click.
        let small = editor(plain(400, 300, WHITE));
        let big = Editor::new(plain(400, 300, WHITE), "x.png", Prefs::default(), (2048, 1536), 56, Scale(200));
        assert_eq!(item(&big, Part::Copy).rect.height(), 2 * item(&small, Part::Copy).rect.height());
        assert_eq!(big.rect.width(), 2 * small.rect.width());
        // Handles are found from as far at 200 % as at 100 % on the screen.
        let mut big = big;
        big.key(Key::Char('c'), none());
        let (x, y) = big.to_screen((0, 0));
        assert_eq!(big.cursor(x + 14, y + 14), Shape::SizeNwse);
    }

    #[test]
    fn the_window_paints_the_picture_and_its_parts_and_a_narrow_window_drops_the_keys_from_the_labels() {
        let mut e = editor(plain(400, 300, 0x123456));
        e.key(Key::Char('a'), none());
        drag(&mut e, (20, 20), (200, 200));
        let mut target = Surface::new(1024, 768, 32);
        let clip = crate::win32::gfx::Region::from_rect(target.bounds());
        e.paint(&mut Painter { surface: &mut target, clip, ox: 0, oy: 0, mirror: None }, true);
        let v = e.view();
        assert_eq!(at(&target, v.left + 300, v.top + 280), 0x123456, "the picture, as it is");
        assert_eq!(at(&target, v.left + 100, v.top + 100), COLOURS[0].0, "the arrow on it");
        // Handles at its ends.
        let (x, y) = e.to_screen((20, 20));
        assert_eq!(at(&target, x, y), theme::ACCENT);
        // Wide enough here for the keys by the names; narrow, without.
        assert_eq!(e.tier(), 0);
        let narrow = Editor::new(plain(400, 300, 0), "x.png", Prefs::default(), (640, 480), 28, Scale::NORMAL);
        assert!(narrow.tier() > 0);
        let tiny = Editor::new(plain(400, 300, 0), "x.png", Prefs::default(), (800, 600), 28, Scale(200));
        assert_eq!(tiny.tier(), 2);
        for e in [&narrow, &tiny] {
            let items = e.items();
            for item in &items {
                assert!(item.rect.right <= e.rect.right && item.rect.left >= e.rect.left, "{:?} in the window", item.id);
            }
        }
    }

    #[test]
    fn a_screen_reader_hears_the_parts_the_picture_the_tool_and_the_keys() {
        let mut e = editor(plain(400, 300, WHITE));
        assert_eq!(
            e.spoken(),
            "Markup, Screenshot 2026-12-17 101530.png, 400 by 300 pixels. Pen, red, 4 pixels. Drag to draw, or press Enter to put the pen down and the arrow keys to draw. Tab for the toolbar, Escape closes."
        );
        e.key(Key::Char('a'), none());
        e.key(Key::Right, none());
        assert_eq!(
            e.spoken(),
            "Markup, Screenshot 2026-12-17 101530.png, 400 by 300 pixels, 1 change, not saved. Arrow, red, 4 pixels. Arrow from 100, 75 to 200, 150. The arrow keys move it, Shift and the arrow keys move its end, Alt and the arrow keys its start, Enter keeps it, Delete removes it. Tab for the toolbar, Escape closes."
        );
        // Tab goes through the parts, each said with its key.
        e.key(Key::Tab, none());
        assert_eq!(e.spoken(), "Crop, toggle button, Off, shortcut C");
        e.key(Key::Right, none());
        e.key(Key::Right, none());
        e.key(Key::Right, none());
        assert_eq!(e.spoken(), "Arrow, toggle button, On, shortcut A");
        e.key(Key::End, none());
        assert_eq!(e.spoken(), "Close, button, shortcut Escape");
        // Shift+Tab from the first part, Tab from the last: the picture.
        e.key(Key::Tab, none());
        assert_eq!(e.focus.id, None);
        // Enter on a part uses it.
        e.key(Key::Tab, none());
        e.key(Key::Char(' '), none());
        assert_eq!(e.tool(), Tool::Crop);
        // A part that cannot be used now says so.
        let e = editor(plain(10, 10, WHITE));
        assert_eq!(panel::describe(&item(&e, Part::Undo)), "Undo, button, shortcut Ctrl+Z, unavailable");
        assert_eq!(panel::describe(&item(&e, Part::Colour(1))), "Yellow, toggle button, Off, shortcut 2");
    }
}
