//! The shapes of OTW's own icons (#1815): flat, rounded, two or three
//! tones each, on the 32-unit square with [`super::MARGIN`] free around.
//! One stroke weight ([`STROKE`]) and one corner radius for boxes
//! ([`RADIUS`]) run through the set; the blues are the shell's accent.
//! Drawn for OTW, not traced from anyone's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{on_circle, Art, Layer, Paint, Shape};
use crate::win32::gfx::Rgb;

/// The width of every stroke, in units.
pub const STROKE: f32 = 2.5;
/// The corners of every large box, in units.
pub const RADIUS: f32 = 3.0;
/// The corners of what sits inside one.
pub(super) const SMALL: f32 = 1.5;

/// The shell's accent, a lighter and a darker tone of it.
pub(super) const BLUE: Rgb = 0x4C8DFF;
pub(super) const BLUE_LIGHT: Rgb = 0x9CC2FF;
pub(super) const BLUE_DARK: Rgb = 0x2F6AD0;
/// Paper, and its shade.
pub(super) const PAPER: Rgb = 0xF4F6FA;
pub(super) const PAPER_SHADE: Rgb = 0xC6D0DF;
/// Metal greys: light (a screen's bezel), middle (a stand, a gear).
pub(super) const SLATE_LIGHT: Rgb = 0xD5DCE7;
pub(super) const SLATE: Rgb = 0x8D98AB;
pub(super) const SLATE_DARK: Rgb = 0x4D5566;
/// A terminal's black.
pub(super) const NIGHT: Rgb = 0x161A21;
/// A folder's two ambers.
pub(super) const AMBER: Rgb = 0xF7C948;
pub(super) const AMBER_BACK: Rgb = 0xD99A25;

pub(super) fn fill(shape: Shape, colour: Rgb) -> Layer {
    Layer { shape, paint: Paint::Fill(colour), clip: None }
}

fn ink(shape: Shape) -> Layer {
    Layer { shape, paint: Paint::Ink, clip: None }
}

fn cut(shape: Shape) -> Layer {
    Layer { shape, paint: Paint::Cut, clip: None }
}

pub(super) fn clipped(mut layer: Layer, clip: Shape) -> Layer {
    layer.clip = Some(clip);
    layer
}

pub(super) fn rect(x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> Shape {
    Shape::Rect { x0, y0, x1, y1, r }
}

pub(super) fn line(x0: f32, y0: f32, x1: f32, y1: f32) -> Shape {
    Shape::Line { x0, y0, x1, y1, w: STROKE }
}

pub(super) fn circle(cx: f32, cy: f32, r: f32) -> Shape {
    Shape::Circle { cx, cy, r }
}

/// A window: a frame in `title`, its title strip `strip` high, round a
/// body in `body` (the frame keeps a white or black body apart from a
/// surface of its colour).
fn window(x0: f32, y0: f32, x1: f32, y1: f32, body: Rgb, title: Rgb, strip: f32) -> Vec<Layer> {
    vec![fill(rect(x0, y0, x1, y1, RADIUS), title), fill(rect(x0 + EDGE, y0 + strip, x1 - EDGE, y1 - EDGE, RADIUS - EDGE), body)]
}

/// The edge round a light sheet or a window's body, in units.
pub(super) const EDGE: f32 = 1.25;
/// A sheet's edge.
pub(super) const PAPER_EDGE: Rgb = 0xA9B4C6;

/// A folder: its back with the tab, then its front from `front` down.
pub(super) fn folder(front: f32) -> Vec<Layer> {
    vec![
        fill(rect(2.0, 5.0, 14.0, 12.0, RADIUS), AMBER_BACK),
        fill(rect(2.0, 7.0, 30.0, 27.0, RADIUS), AMBER_BACK),
        fill(rect(2.0, front, 30.0, 27.0, RADIUS), AMBER),
    ]
}

/// A sheet with its corner folded, nothing on it.
pub(super) fn sheet() -> Vec<Layer> {
    let page = rect(6.0, 2.0, 26.0, 30.0, RADIUS);
    let inner = rect(6.0 + EDGE, 2.0 + EDGE, 26.0 - EDGE, 30.0 - EDGE, RADIUS - EDGE);
    let e = EDGE;
    vec![
        clipped(fill(Shape::Poly(vec![(6.0, 2.0), (18.0, 2.0), (26.0, 10.0), (26.0, 30.0), (6.0, 30.0)]), PAPER_EDGE), page.clone()),
        clipped(fill(Shape::Poly(vec![(6.0 + e, 2.0 + e), (18.0 - e * 0.4, 2.0 + e), (26.0 - e, 10.0 + e * 0.4), (26.0 - e, 30.0 - e), (6.0 + e, 30.0 - e)]), PAPER), inner),
        clipped(fill(Shape::Poly(vec![(18.0, 2.0), (18.0, 10.0), (26.0, 10.0)]), PAPER_EDGE), page),
    ]
}

/// The shapes of `art`, bottom first.
pub fn layers(art: Art) -> Vec<Layer> {
    if let Art::Page(page) = art {
        return super::pages::layers(page);
    }
    if let Some(layers) = super::files::layers(art).or_else(|| super::symbols::layers(art)) {
        return layers;
    }
    match art {
        Art::Computer => {
            let screen = rect(5.0, 7.0, 27.0, 20.0, SMALL);
            vec![
                fill(rect(12.5, 21.0, 19.5, 26.0, 0.0), SLATE),
                fill(rect(8.0, 25.0, 24.0, 28.0, SMALL), SLATE),
                fill(rect(3.0, 5.0, 29.0, 22.0, RADIUS), SLATE_LIGHT),
                fill(screen.clone(), BLUE),
                // Light falling across the screen's upper left.
                clipped(fill(Shape::Poly(vec![(5.0, 7.0), (21.0, 7.0), (5.0, 18.0)]), BLUE_LIGHT), screen),
            ]
        }
        Art::Folder => folder(11.0),
        Art::Documents => {
            let mut out = folder(14.0);
            out.insert(2, fill(rect(6.0, 8.5, 26.0, 22.0, SMALL), PAPER));
            out.insert(3, fill(line(10.0, 12.0, 20.0, 12.0), BLUE));
            out
        }
        Art::Document => {
            let mut out = sheet();
            out.push(fill(line(10.5, 15.0, 21.5, 15.0), BLUE));
            out.push(fill(line(10.5, 20.0, 21.5, 20.0), SLATE));
            out.push(fill(line(10.5, 25.0, 17.5, 25.0), SLATE));
            out
        }
        Art::AppCenter => vec![
            fill(Shape::Arc { cx: 16.0, cy: 11.0, r: 5.5, w: STROKE, from: 0.0, sweep: 180.0 }, BLUE_DARK),
            fill(rect(4.0, 10.0, 28.0, 29.0, RADIUS), BLUE),
            fill(line(16.0, 14.5, 16.0, 23.5), PAPER),
            fill(line(12.0, 20.0, 16.0, 24.0), PAPER),
            fill(line(20.0, 20.0, 16.0, 24.0), PAPER),
        ],
        Art::Settings => {
            // Eight teeth around a wheel.
            let mut points = Vec::new();
            for k in 0..8 {
                let a = k as f32 * 45.0;
                points.push(on_circle(16.0, 16.0, 11.0, a - 22.5));
                points.push(on_circle(16.0, 16.0, 11.5, a - 13.0));
                points.push(on_circle(16.0, 16.0, 14.0, a - 9.5));
                points.push(on_circle(16.0, 16.0, 14.0, a + 9.5));
                points.push(on_circle(16.0, 16.0, 11.5, a + 13.0));
            }
            vec![
                fill(Shape::Poly(points), SLATE),
                fill(circle(16.0, 16.0, 11.5), SLATE),
                fill(circle(16.0, 16.0, 8.0), SLATE_LIGHT),
                cut(circle(16.0, 16.0, 4.0)),
            ]
        }
        Art::Terminal => {
            let mut out = window(2.0, 5.0, 30.0, 27.0, NIGHT, SLATE_DARK, 5.0);
            out.push(fill(line(8.0, 13.5, 12.0, 17.0), BLUE_LIGHT));
            out.push(fill(line(12.0, 17.0, 8.0, 20.5), BLUE_LIGHT));
            out.push(fill(line(15.0, 21.0, 22.0, 21.0), PAPER));
            out
        }
        Art::TaskManager => {
            let mut out = window(3.0, 4.0, 29.0, 28.0, PAPER, BLUE_DARK, 5.0);
            let graph = [(7.5, 22.0), (11.5, 17.0), (15.0, 19.5), (19.0, 12.5), (22.0, 16.0), (24.5, 13.5)];
            for pair in graph.windows(2) {
                out.push(fill(line(pair[0].0, pair[0].1, pair[1].0, pair[1].1), BLUE));
            }
            out.push(fill(Shape::Line { x0: 7.5, y0: 24.5, x1: 24.5, y1: 24.5, w: 1.5 }, PAPER_SHADE));
            out
        }
        Art::Notepad => {
            // A pad under its blue cover strip, three lines of writing,
            // and a pencil across its corner, set off by a gap.
            let mut out = window(4.0, 3.0, 24.0, 29.0, PAPER, BLUE, 5.0);
            out.push(fill(line(8.5, 13.5, 19.5, 13.5), SLATE));
            out.push(fill(line(8.5, 18.5, 19.5, 18.5), SLATE));
            out.push(fill(line(8.5, 23.5, 14.5, 23.5), SLATE));
            out.push(cut(Shape::Line { x0: 27.5, y0: 12.5, x1: 19.0, y1: 25.5, w: 6.5 }));
            out.push(fill(Shape::Line { x0: 27.5, y0: 12.5, x1: 19.0, y1: 25.5, w: 3.5 }, AMBER));
            out.push(fill(Shape::Line { x0: 19.8, y0: 24.3, x1: 19.0, y1: 25.5, w: 2.0 }, SLATE_DARK));
            out
        }
        Art::Calculator => {
            // Its case, the display, and three rows of keys: the last
            // one, in the accent, is =.
            let mut out = vec![fill(rect(6.0, 2.0, 26.0, 30.0, RADIUS), SLATE_DARK), fill(rect(9.0, 5.0, 23.0, 11.0, SMALL), BLUE_LIGHT)];
            for (row, y) in [14.0, 19.25, 24.5].into_iter().enumerate() {
                for (column, x) in [9.0, 14.25, 19.5].into_iter().enumerate() {
                    let colour = if (row, column) == (2, 2) { BLUE } else { PAPER };
                    out.push(fill(rect(x, y, x + 3.5, y + 3.5, 1.0), colour));
                }
            }
            out
        }
        Art::Run => {
            let mut out = window(3.0, 8.0, 24.0, 29.0, PAPER, BLUE_DARK, 5.0);
            // The arrow, set off from the window by a gap.
            out.push(cut(Shape::Line { x0: 12.0, y0: 21.0, x1: 24.0, y1: 9.0, w: STROKE + 3.0 }));
            out.push(cut(Shape::Poly(vec![(30.5, 1.5), (30.5, 15.0), (17.0, 1.5)])));
            out.push(fill(line(12.0, 21.0, 24.0, 9.0), BLUE));
            out.push(fill(Shape::Poly(vec![(29.0, 3.0), (29.0, 13.0), (19.0, 3.0)]), BLUE));
            out
        }
        Art::Help => {
            let end = on_circle(16.0, 12.5, 4.5, -45.0);
            vec![
                fill(circle(16.0, 16.0, 14.0), BLUE),
                fill(Shape::Arc { cx: 16.0, cy: 12.5, r: 4.5, w: 3.0, from: -45.0, sweep: 225.0 }, PAPER),
                fill(Shape::Line { x0: end.0, y0: end.1, x1: 16.0, y1: 18.0, w: 3.0 }, PAPER),
                fill(Shape::Line { x0: 16.0, y0: 18.0, x1: 16.0, y1: 19.0, w: 3.0 }, PAPER),
                fill(circle(16.0, 23.75, 1.9), PAPER),
            ]
        }
        Art::Power => vec![
            ink(Shape::Arc { cx: 16.0, cy: 17.0, r: 11.0, w: STROKE + 0.25, from: 125.0, sweep: 290.0 }),
            ink(Shape::Line { x0: 16.0, y0: 3.5, x1: 16.0, y1: 15.0, w: STROKE + 0.25 }),
        ],
        Art::Lock => vec![
            fill(Shape::Arc { cx: 16.0, cy: 12.0, r: 6.5, w: 3.0, from: 0.0, sweep: 180.0 }, SLATE),
            fill(Shape::Line { x0: 9.5, y0: 12.0, x1: 9.5, y1: 15.0, w: 3.0 }, SLATE),
            fill(Shape::Line { x0: 22.5, y0: 12.0, x1: 22.5, y1: 15.0, w: 3.0 }, SLATE),
            fill(rect(5.0, 14.0, 27.0, 29.0, RADIUS), BLUE),
            fill(circle(16.0, 20.5, 2.25), BLUE_DARK),
            fill(Shape::Line { x0: 16.0, y0: 21.0, x1: 16.0, y1: 25.0, w: 2.0 }, BLUE_DARK),
        ],
        Art::User => vec![
            clipped(fill(circle(16.0, 33.0, 13.0), BLUE), rect(0.0, 0.0, 32.0, 29.5, 0.0)),
            fill(circle(16.0, 11.0, 6.5), BLUE_LIGHT),
        ],
        Art::Program => {
            let mut out = window(3.0, 6.0, 29.0, 26.0, PAPER, BLUE, 6.0);
            out.push(fill(rect(7.0, 15.0, 17.0, 17.0, 1.0), PAPER_SHADE));
            out.push(fill(rect(7.0, 19.5, 22.0, 21.5, 1.0), PAPER_SHADE));
            out
        }
        // Drawn by the families above.
        _ => Vec::new(),
    }
}
