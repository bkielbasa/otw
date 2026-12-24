//! OTW's own icons drawn from shapes (#1815): each is a list of filled
//! shapes (rounded rectangles, circles, rings, arcs, strokes, polygons) on
//! a 32-unit square, rendered at whatever size it is drawn at with 4x4
//! samples a pixel, so it is crisp and anti-aliased at 16, 24, 32 or 48
//! pixels alike instead of a 16-pixel picture made larger. The set itself
//! is in [`set`]; the taskbar's buttons, the Menu's tiles, lists and band
//! draw these where a builtin's 16-pixel [`Builtin`] bitmap was stretched.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use crate::shell::icons::{Bitmap, Builtin};
use crate::win32::gfx::Rgb;
use crate::win32::user::Painter;

mod set;
#[cfg(test)]
mod tests;

/// The design square's side: shapes are given in these units.
pub const UNITS: f32 = 32.0;
/// Room every icon leaves free along each side of the square, in units.
pub const MARGIN: f32 = 2.0;
/// Samples a pixel along each axis.
const SAMPLES: i32 = 4;

/// One of OTW's own icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Art {
    /// A screen on its stand (Explorer, the computer).
    Computer,
    Folder,
    /// A folder holding a sheet (the user's documents).
    Documents,
    /// A sheet with its corner folded and lines of text.
    Document,
    /// A bag with an arrow down into it (the App Center).
    AppCenter,
    /// A gear.
    Settings,
    /// A dark window with a prompt.
    Terminal,
    /// A window with a graph.
    TaskManager,
    /// A window and an arrow leaving it (Run...).
    Run,
    /// A question mark on a disc.
    Help,
    /// The power symbol, in the ink it is drawn with.
    Power,
    /// A padlock.
    Lock,
    /// A person.
    User,
    /// A window (a program with no icon of its own).
    Program,
}

/// Every icon of the set.
pub const ALL: [Art; 14] = [
    Art::Computer,
    Art::Folder,
    Art::Documents,
    Art::Document,
    Art::AppCenter,
    Art::Settings,
    Art::Terminal,
    Art::TaskManager,
    Art::Run,
    Art::Help,
    Art::Power,
    Art::Lock,
    Art::User,
    Art::Program,
];

impl Art {
    /// The 16-pixel bitmap of the older set that stands for it where a
    /// bitmap is needed (a popup menu's item).
    pub fn legacy(self) -> Builtin {
        match self {
            Art::Computer => Builtin::Computer,
            Art::Folder | Art::Documents => Builtin::Folder,
            Art::Document | Art::Help => Builtin::TextDocument,
            Art::AppCenter | Art::Terminal | Art::Program => Builtin::Program,
            Art::Settings => Builtin::Settings,
            Art::TaskManager => Builtin::Tasks,
            Art::Run => Builtin::Run,
            Art::Power => Builtin::ShutDown,
            Art::Lock => Builtin::Shield,
            Art::User => Builtin::User,
        }
    }

    /// The one drawn for a builtin bitmap, where the set has one.
    pub fn of(builtin: Builtin) -> Option<Art> {
        Some(match builtin {
            Builtin::Computer => Art::Computer,
            Builtin::Folder => Art::Folder,
            Builtin::Document | Builtin::TextDocument => Art::Document,
            Builtin::Settings => Art::Settings,
            Builtin::Tasks => Art::TaskManager,
            Builtin::Run => Art::Run,
            Builtin::ShutDown => Art::Power,
            Builtin::User => Art::User,
            Builtin::Program => Art::Program,
            _ => return None,
        })
    }
}

// ── Shapes ───────────────────────────────────────────────────────────────

/// A filled shape, in units of the 32-unit square (y down).
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// A rectangle from (x0, y0) to (x1, y1) with corners of radius `r`.
    Rect { x0: f32, y0: f32, x1: f32, y1: f32, r: f32 },
    Circle { cx: f32, cy: f32, r: f32 },
    /// A band `w` wide along the circle of radius `r`.
    Ring { cx: f32, cy: f32, r: f32, w: f32 },
    /// A part of a ring with round ends: from `from` degrees (0 to the
    /// right, 90 up) on `sweep` degrees anticlockwise.
    Arc { cx: f32, cy: f32, r: f32, w: f32, from: f32, sweep: f32 },
    /// A stroke `w` wide from one point to another, with round ends.
    Line { x0: f32, y0: f32, x1: f32, y1: f32, w: f32 },
    /// A polygon (non-zero winding).
    Poly(Vec<(f32, f32)>),
}

/// What a layer does where its shape is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    Fill(Rgb),
    /// The colour the icon is drawn with (a symbol's: the text's).
    Ink,
    /// Makes what is under it transparent again (a hole, a gap).
    Cut,
}

/// A shape painted, inside `clip` when there is one.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub shape: Shape,
    pub paint: Paint,
    pub clip: Option<Shape>,
}

fn dist2_to_segment(px: f32, py: f32, (x0, y0): (f32, f32), (x1, y1): (f32, f32)) -> f32 {
    let (dx, dy) = (x1 - x0, y1 - y0);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((px - x0) * dx + (py - y0) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    let (qx, qy) = (x0 + t * dx - px, y0 + t * dy - py);
    qx * qx + qy * qy
}

/// A point at `deg` degrees on a circle (0 to the right, 90 up).
pub fn on_circle(cx: f32, cy: f32, r: f32, deg: f32) -> (f32, f32) {
    let a = deg * core::f32::consts::PI / 180.0;
    (cx + r * a.cos(), cy - r * a.sin())
}

impl Shape {
    /// Whether the point is inside.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        match self {
            Shape::Rect { x0, y0, x1, y1, r } => {
                if x < *x0 || x > *x1 || y < *y0 || y > *y1 {
                    return false;
                }
                let r = r.min((x1 - x0) / 2.0).min((y1 - y0) / 2.0);
                let (cx, cy) = (x.clamp(x0 + r, x1 - r), y.clamp(y0 + r, y1 - r));
                (x - cx) * (x - cx) + (y - cy) * (y - cy) <= r * r
            }
            Shape::Circle { cx, cy, r } => (x - cx) * (x - cx) + (y - cy) * (y - cy) <= r * r,
            Shape::Ring { cx, cy, r, w } => {
                let d2 = (x - cx) * (x - cx) + (y - cy) * (y - cy);
                let (inner, outer) = ((r - w / 2.0).max(0.0), r + w / 2.0);
                d2 >= inner * inner && d2 <= outer * outer
            }
            Shape::Arc { cx, cy, r, w, from, sweep } => {
                let ends = [on_circle(*cx, *cy, *r, *from), on_circle(*cx, *cy, *r, from + sweep)];
                if ends.iter().any(|(ex, ey)| (x - ex) * (x - ex) + (y - ey) * (y - ey) <= w * w / 4.0) {
                    return true;
                }
                if !(Shape::Ring { cx: *cx, cy: *cy, r: *r, w: *w }).contains(x, y) {
                    return false;
                }
                // The point's direction, upward positive, against the arc's
                // two ends (anticlockwise from `from`).
                let (px, py) = (x - cx, cy - y);
                let (s, e) = (on_circle(0.0, 0.0, 1.0, *from), on_circle(0.0, 0.0, 1.0, from + sweep));
                let (s, e) = ((s.0, -s.1), (e.0, -e.1));
                let cross = |a: (f32, f32), b: (f32, f32)| a.0 * b.1 - a.1 * b.0;
                let p = (px, py);
                if *sweep >= 360.0 {
                    true
                } else if *sweep <= 180.0 {
                    cross(s, p) >= 0.0 && cross(p, e) >= 0.0
                } else {
                    !(cross(e, p) > 0.0 && cross(p, s) > 0.0)
                }
            }
            Shape::Line { x0, y0, x1, y1, w } => dist2_to_segment(x, y, (*x0, *y0), (*x1, *y1)) <= w * w / 4.0,
            Shape::Poly(points) => {
                let mut winding = 0;
                for (i, &(ax, ay)) in points.iter().enumerate() {
                    let (bx, by) = points[(i + 1) % points.len()];
                    let side = (bx - ax) * (y - ay) - (x - ax) * (by - ay);
                    if ay <= y {
                        if by > y && side > 0.0 {
                            winding += 1;
                        }
                    } else if by <= y && side < 0.0 {
                        winding -= 1;
                    }
                }
                winding != 0
            }
        }
    }

    /// A box around it, in units: (left, top, right, bottom).
    pub fn bounds(&self) -> (f32, f32, f32, f32) {
        match self {
            Shape::Rect { x0, y0, x1, y1, .. } => (*x0, *y0, *x1, *y1),
            Shape::Circle { cx, cy, r } => (cx - r, cy - r, cx + r, cy + r),
            Shape::Ring { cx, cy, r, w } | Shape::Arc { cx, cy, r, w, .. } => (cx - r - w / 2.0, cy - r - w / 2.0, cx + r + w / 2.0, cy + r + w / 2.0),
            Shape::Line { x0, y0, x1, y1, w } => (x0.min(*x1) - w / 2.0, y0.min(*y1) - w / 2.0, x0.max(*x1) + w / 2.0, y0.max(*y1) + w / 2.0),
            Shape::Poly(points) => points.iter().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |(l, t, r, b), &(x, y)| (l.min(x), t.min(y), r.max(x), b.max(y))),
        }
    }
}

// ── Rendering ────────────────────────────────────────────────────────────

/// An icon rendered: `size` square, each pixel its colour and coverage
/// (0 nothing, 255 whole).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub size: i32,
    pub pixels: Vec<(Rgb, u8)>,
}

impl Image {
    pub fn at(&self, x: i32, y: i32) -> (Rgb, u8) {
        self.pixels[(y * self.size + x) as usize]
    }
}

/// Render `layers` at `size` pixels, `ink` standing for [`Paint::Ink`].
pub fn rasterise(layers: &[Layer], size: i32, ink: Rgb) -> Image {
    let size = size.max(1);
    let n = (size * size) as usize;
    let mut pixels = vec![(0, 0u8); n];
    let unit = UNITS / size as f32;
    // Each layer's pixels, from its box.
    let boxes: Vec<(i32, i32, i32, i32)> = layers
        .iter()
        .map(|l| {
            let (a, b, c, d) = l.shape.bounds();
            let to = |v: f32| (v / unit) as i32;
            (to(a).max(0) - 1, to(b).max(0) - 1, (to(c) + 1).min(size - 1), (to(d) + 1).min(size - 1))
        })
        .collect();
    let total = (SAMPLES * SAMPLES) as u32;
    for py in 0..size {
        for px in 0..size {
            let relevant: Vec<usize> = (0..layers.len()).filter(|&i| {
                let (l, t, r, b) = boxes[i];
                px >= l && px <= r && py >= t && py <= b
            }).collect();
            if relevant.is_empty() {
                continue;
            }
            let (mut count, mut sum) = (0u32, [0u32; 3]);
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let x = (px as f32 + (sx as f32 + 0.5) / SAMPLES as f32) * unit;
                    let y = (py as f32 + (sy as f32 + 0.5) / SAMPLES as f32) * unit;
                    let mut colour = None;
                    for &i in &relevant {
                        let layer = &layers[i];
                        if layer.shape.contains(x, y) && layer.clip.as_ref().is_none_or(|c| c.contains(x, y)) {
                            colour = match layer.paint {
                                Paint::Fill(c) => Some(c),
                                Paint::Ink => Some(ink),
                                Paint::Cut => None,
                            };
                        }
                    }
                    if let Some(c) = colour {
                        count += 1;
                        sum[0] += (c >> 16) & 0xFF;
                        sum[1] += (c >> 8) & 0xFF;
                        sum[2] += c & 0xFF;
                    }
                }
            }
            if count > 0 {
                let avg = |c: u32| (c + count / 2) / count;
                pixels[(py * size + px) as usize] = ((avg(sum[0]) << 16) | (avg(sum[1]) << 8) | avg(sum[2]), ((count * 255 + total / 2) / total) as u8);
            }
        }
    }
    Image { size, pixels }
}

/// `art` at `size` pixels, remembered (`ink` for a symbol drawn in it).
pub fn render(art: Art, size: i32, ink: Rgb) -> Arc<Image> {
    static CACHE: OnceLock<Mutex<HashMap<(Art, i32, Rgb), Arc<Image>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(hit) = cache.lock().unwrap_or_else(|p| p.into_inner()).get(&(art, size, ink)) {
        return hit.clone();
    }
    let image = Arc::new(rasterise(&set::layers(art), size, ink));
    let mut cache = cache.lock().unwrap_or_else(|p| p.into_inner());
    if cache.len() > 256 {
        cache.clear();
    }
    cache.insert((art, size, ink), image.clone());
    image
}

fn blend(fg: Rgb, bg: Rgb, coverage: u8) -> Rgb {
    let c = u32::from(coverage);
    let mix = |shift: u32| {
        let (f, b) = ((fg >> shift) & 0xFF, (bg >> shift) & 0xFF);
        ((f * c + b * (255 - c) + 127) / 255) << shift
    };
    mix(16) | mix(8) | mix(0)
}

/// Draw `art` `size` pixels square at (x, y) over what is there.
pub fn draw(p: &mut Painter<'_>, art: Art, x: i32, y: i32, size: i32, ink: Rgb) {
    // Zoomed (#1802): rendered at its size on the screen.
    if p.zoom.active() {
        let (zoom, side) = (p.zoom, p.zoom.size(size));
        return p.unzoomed(|p| draw(p, art, zoom.map_x(x), zoom.map_y(y), side, ink));
    }
    let image = render(art, size, ink);
    for dy in 0..image.size {
        for dx in 0..image.size {
            let (rgb, alpha) = image.at(dx, dy);
            if alpha == 0 {
                continue;
            }
            let colour = if alpha == 255 {
                rgb
            } else {
                let at = p.place(x + dx, 1);
                match p.surface.get(at + p.ox, y + dy + p.oy) {
                    Some(under) => blend(rgb, under, alpha),
                    None => continue,
                }
            };
            p.pixel(x + dx, y + dy, colour);
        }
    }
}

/// The bitmap of `art` at `size`, its edges kept where at least half
/// shows (for what draws only bitmaps).
pub fn bitmap(art: Art, size: i32, ink: Rgb) -> Bitmap {
    let image = render(art, size, ink);
    Bitmap { width: size, height: size, pixels: image.pixels.iter().map(|&(rgb, a)| (a >= 128).then_some(rgb)).collect() }
}

// ── What a place shows ───────────────────────────────────────────────────

/// An icon as a button, a tile or a row shows it: a program's bitmap, or
/// one of OTW's own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picture {
    Bitmap(Bitmap),
    Art(Art),
}

impl Picture {
    /// A program's bitmap; the generic program's builtin one is drawn as
    /// the set's window instead.
    pub fn of_bitmap(bitmap: Bitmap) -> Picture {
        if bitmap == crate::shell::icons::builtin(Builtin::Program) {
            Picture::Art(Art::Program)
        } else {
            Picture::Bitmap(bitmap)
        }
    }

    /// Draw it `size` pixels square at (x, y).
    pub fn draw(&self, p: &mut Painter<'_>, x: i32, y: i32, size: i32) {
        if p.zoom.active() {
            let (zoom, side) = (p.zoom, p.zoom.size(size));
            return p.unzoomed(|p| self.draw(p, zoom.map_x(x), zoom.map_y(y), side));
        }
        match self {
            Picture::Bitmap(bitmap) => crate::shell::dock::paint::draw_icon(p, bitmap, x, y, size),
            Picture::Art(art) => draw(p, *art, x, y, size, crate::win32::theme::text()),
        }
    }
}
