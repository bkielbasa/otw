//! The set's symbols (#1822): line drawings in the ink, the text's colour,
//! as [`Art::Power`] is: the notification area's network, volume,
//! microphone, bell, Bluetooth and bridge, the quick settings' tiles, the
//! kinds of device, and the symbols the pages of Settings carry on their
//! tiles. One stroke ([`SYMBOL`]) runs through them; a part that is not
//! lit (a Wi-Fi fan's arcs beyond its signal, the radio off) is the ink
//! dimmed. Drawn for OTW, not traced from anyone's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::set::{AMBER, NIGHT, STROKE};
use super::{on_circle, Art, Badge, Layer, Paint, Shape};

/// A symbol's stroke, in units (a little heavier than a picture's lines,
/// as the symbol is all line).
pub const SYMBOL: f32 = STROKE + 0.25;

pub(super) fn ink(shape: Shape) -> Layer {
    Layer { shape, paint: Paint::Ink, clip: None }
}

fn faint(shape: Shape) -> Layer {
    Layer { shape, paint: Paint::Faint, clip: None }
}

pub(super) fn cut(shape: Shape) -> Layer {
    Layer { shape, paint: Paint::Cut, clip: None }
}

fn stroke(x0: f32, y0: f32, x1: f32, y1: f32) -> Shape {
    Shape::Line { x0, y0, x1, y1, w: SYMBOL }
}

fn arc(cx: f32, cy: f32, r: f32, from: f32, sweep: f32) -> Shape {
    Shape::Arc { cx, cy, r, w: SYMBOL, from, sweep }
}

fn circle(cx: f32, cy: f32, r: f32) -> Shape {
    Shape::Circle { cx, cy, r }
}

fn rect(x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> Shape {
    Shape::Rect { x0, y0, x1, y1, r }
}

/// Strokes through `points` in turn (round joins), back to the first
/// when `closed`.
fn path(points: &[(f32, f32)], closed: bool) -> Vec<Layer> {
    let n = points.len();
    let pairs = if closed { n } else { n - 1 };
    (0..pairs).map(|i| ink(stroke(points[i].0, points[i].1, points[(i + 1) % n].0, points[(i + 1) % n].1))).collect()
}

/// A box drawn as its outline, one stroke wide (before what goes in it:
/// its inside is cut).
fn outline(x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> Vec<Layer> {
    let w = SYMBOL;
    vec![ink(rect(x0, y0, x1, y1, r)), cut(rect(x0 + w, y0 + w, x1 - w, y1 - w, (r - w).max(0.5)))]
}

/// The symbol struck through from its upper left, with a gap each side of
/// the stroke.
fn struck(mut layers: Vec<Layer>) -> Vec<Layer> {
    layers.push(cut(Shape::Line { x0: 4.0, y0: 4.0, x1: 28.0, y1: 28.0, w: SYMBOL + 3.0 }));
    layers.push(ink(stroke(5.0, 5.0, 27.0, 27.0)));
    layers
}

/// The badge's place: a disc in the lower right corner.
const BADGE: (f32, f32) = (24.5, 24.5);

/// `badge` over the symbol's lower right corner, the symbol cleared round
/// it.
fn badged(mut layers: Vec<Layer>, badge: Badge) -> Vec<Layer> {
    let (cx, cy) = BADGE;
    match badge {
        Badge::None => {}
        Badge::NoInternet => {
            layers.push(cut(circle(cx, cy, 8.0)));
            let triangle = vec![(cx, cy - 6.5), (cx + 5.5, cy + 5.0), (cx - 5.5, cy + 5.0)];
            layers.push(Layer { shape: Shape::Poly(triangle), paint: Paint::Fill(AMBER), clip: None });
            layers.push(Layer { shape: Shape::Line { x0: cx, y0: cy - 2.5, x1: cx, y1: cy + 0.5, w: 2.0 }, paint: Paint::Fill(NIGHT), clip: None });
            layers.push(Layer { shape: circle(cx, cy + 3.0, 1.1), paint: Paint::Fill(NIGHT), clip: None });
        }
        Badge::Off => {
            layers.push(cut(circle(cx, cy, 7.5)));
            layers.push(ink(stroke(cx - 4.0, cy - 4.0, cx + 4.0, cy + 4.0)));
            layers.push(ink(stroke(cx + 4.0, cy - 4.0, cx - 4.0, cy + 4.0)));
        }
    }
    layers
}

/// Wi-Fi's fan: a dot and three arcs, `bars` of them lit from the dot.
fn fan(bars: u8) -> Vec<Layer> {
    let (cx, cy) = (16.0, 24.5);
    let lit = |part: u8, shape: Shape| if part < bars { ink(shape) } else { faint(shape) };
    let mut out = vec![lit(0, circle(cx, cy, 2.75))];
    for (i, r) in [7.0f32, 12.0, 17.0].iter().enumerate() {
        out.push(lit(i as u8 + 1, arc(cx, cy, *r, 45.0, 90.0)));
    }
    out
}

/// A loudspeaker (its box and cone), its waves after.
fn speaker(waves: usize) -> Vec<Layer> {
    let mut out = path(&[(4.5, 12.5), (9.5, 12.5), (15.5, 6.5), (15.5, 25.5), (9.5, 19.5), (4.5, 19.5)], true);
    for r in [4.5f32, 8.5, 12.5].iter().take(waves) {
        out.push(ink(arc(15.5, 16.0, *r, -42.0, 84.0)));
    }
    out
}

/// A screen, its inside `y1` down.
fn screen(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<Layer> {
    outline(x0, y0, x1, y1, 3.0)
}

/// A person: a head on shoulders, `k` the size (1: the whole square).
fn person(cx: f32, top: f32, k: f32) -> Vec<Layer> {
    let head = 5.25 * k;
    let shoulders = 10.5 * k;
    let bottom = top + 25.5 * k;
    vec![
        ink(circle(cx, top + head, head)),
        Layer { shape: circle(cx, bottom + shoulders * 0.35, shoulders), paint: Paint::Ink, clip: Some(rect(0.0, 0.0, 32.0, bottom, 0.0)) },
    ]
}

/// The symbols a page of Settings carries that are not an icon of their
/// own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    Person,
    People,
    Palette,
    Taskbar,
    Clipboard,
    Search,
    Apps,
    Wall,
    About,
    Install,
    Letter,
}

pub(super) fn mark(mark: Mark) -> Vec<Layer> {
    match mark {
        Mark::Person => person(16.0, 3.0, 1.0),
        Mark::People => {
            // The one behind, then room cut round the one in front.
            let mut out = person(21.5, 4.5, 0.8);
            out.push(cut(circle(12.5, 10.0, 7.25)));
            out.push(Layer { shape: circle(12.5, 33.5, 13.0), paint: Paint::Cut, clip: None });
            out.extend(person(12.5, 5.0, 0.85));
            out
        }
        Mark::Palette => vec![
            ink(circle(16.0, 16.0, 13.0)),
            cut(circle(22.0, 21.5, 3.75)),
            cut(circle(10.5, 12.0, 2.4)),
            cut(circle(17.0, 9.0, 2.4)),
            cut(circle(23.0, 13.0, 2.4)),
            cut(circle(10.5, 19.5, 2.4)),
        ],
        Mark::Taskbar => {
            let mut out = screen(3.0, 5.0, 29.0, 27.0);
            out.push(ink(rect(3.0, 20.0, 29.0, 27.0, 3.0)));
            out.push(cut(rect(7.5, 22.5, 10.5, 24.5, 0.5)));
            out.push(cut(rect(13.0, 22.5, 16.0, 24.5, 0.5)));
            out
        }
        Mark::Clipboard => {
            let mut out = outline(6.5, 6.0, 25.5, 29.5, 3.0);
            out.push(cut(rect(10.5, 2.5, 21.5, 9.5, 2.0)));
            out.push(ink(rect(12.5, 3.5, 19.5, 8.5, 1.5)));
            out.push(ink(stroke(11.5, 15.5, 20.5, 15.5)));
            out.push(ink(stroke(11.5, 21.5, 17.5, 21.5)));
            out
        }
        Mark::Search => vec![ink(Shape::Ring { cx: 13.5, cy: 13.5, r: 8.5, w: SYMBOL }), ink(Shape::Line { x0: 20.0, y0: 20.0, x1: 27.5, y1: 27.5, w: SYMBOL + 0.5 })],
        Mark::Apps => {
            let mut out = Vec::new();
            for (x, y) in [(4.0, 4.0), (17.5, 4.0), (4.0, 17.5), (17.5, 17.5)] {
                out.push(ink(rect(x, y, x + 10.5, y + 10.5, 2.5)));
            }
            out
        }
        Mark::Wall => {
            let mut out = vec![ink(rect(3.5, 6.0, 28.5, 26.0, 2.0))];
            for y in [12.5, 19.5] {
                out.push(cut(Shape::Line { x0: 2.0, y0: y, x1: 30.0, y1: y, w: 1.75 }));
            }
            for (x, y0, y1) in [(16.0, 6.0, 12.5), (10.0, 12.5, 19.5), (22.0, 12.5, 19.5), (16.0, 19.5, 26.0)] {
                out.push(cut(Shape::Line { x0: x, y0, x1: x, y1, w: 1.75 }));
            }
            out
        }
        Mark::About => vec![ink(circle(16.0, 7.5, 2.75)), ink(Shape::Line { x0: 16.0, y0: 14.0, x1: 16.0, y1: 26.0, w: SYMBOL + 1.0 })],
        // An arrow down into a disk.
        // A capital T with its foot: type.
        Mark::Letter => vec![ink(rect(6.0, 5.0, 26.0, 10.0, 1.0)), ink(rect(13.5, 5.0, 18.5, 27.0, 1.0)), ink(rect(10.0, 24.0, 22.0, 27.0, 1.0))],
        Mark::Install => {
            let mut out = outline(4.5, 20.0, 27.5, 28.5, 3.0);
            out.push(ink(stroke(16.0, 3.5, 16.0, 11.0)));
            out.push(ink(Shape::Poly(vec![(10.5, 10.0), (21.5, 10.0), (16.0, 16.5)])));
            out
        }
    }
}

/// The shapes of a symbol, bottom first; `None` for what is not one.
pub(super) fn layers(art: Art) -> Option<Vec<Layer>> {
    Some(match art {
        Art::Network => vec![
            ink(Shape::Ring { cx: 16.0, cy: 16.0, r: 12.5, w: SYMBOL }),
            // Two meridians: arcs of circles through the poles.
            ink(arc(27.45, 16.0, 16.95, 132.5, 95.0)),
            ink(arc(4.55, 16.0, 16.95, -47.5, 95.0)),
            ink(stroke(4.5, 16.0, 27.5, 16.0)),
        ],
        Art::Wired(badge) => {
            let mut out = screen(4.0, 3.5, 28.0, 19.5);
            out.push(ink(stroke(16.0, 19.5, 16.0, 26.0)));
            out.push(ink(stroke(6.0, 27.0, 26.0, 27.0)));
            badged(out, badge)
        }
        Art::Wifi { bars, badge } => badged(fan(bars), badge),
        Art::Airplane => vec![ink(Shape::Poly(vec![
            (16.0, 2.5),
            (18.0, 5.0),
            (18.0, 12.5),
            (28.5, 18.5),
            (28.5, 21.5),
            (18.0, 18.0),
            (18.0, 24.5),
            (21.5, 27.0),
            (21.5, 29.5),
            (16.0, 28.0),
            (10.5, 29.5),
            (10.5, 27.0),
            (14.0, 24.5),
            (14.0, 18.0),
            (3.5, 21.5),
            (3.5, 18.5),
            (14.0, 12.5),
            (14.0, 5.0),
        ]))],
        Art::Speaker => speaker(3),
        Art::SpeakerMid => speaker(2),
        Art::SpeakerLow => speaker(1),
        Art::SpeakerMuted => {
            let mut out = speaker(0);
            out.push(ink(stroke(20.5, 12.0, 27.5, 20.0)));
            out.push(ink(stroke(27.5, 12.0, 20.5, 20.0)));
            out
        }
        Art::Microphone | Art::MicrophoneMuted => {
            let mut out = outline(11.0, 2.5, 21.0, 19.5, 5.0);
            out.push(ink(arc(16.0, 13.5, 9.0, 180.0, 180.0)));
            out.push(ink(stroke(16.0, 22.5, 16.0, 28.0)));
            out.push(ink(stroke(11.0, 28.5, 21.0, 28.5)));
            if art == Art::MicrophoneMuted { struck(out) } else { out }
        }
        Art::Bell | Art::BellOff => {
            let mut out = vec![
                ink(arc(16.0, 13.0, 7.5, 0.0, 180.0)),
                ink(stroke(8.5, 13.0, 8.5, 19.5)),
                ink(stroke(23.5, 13.0, 23.5, 19.5)),
                ink(stroke(8.5, 19.5, 5.0, 23.5)),
                ink(stroke(23.5, 19.5, 27.0, 23.5)),
                ink(stroke(5.0, 23.5, 27.0, 23.5)),
                ink(arc(16.0, 25.0, 3.5, 180.0, 180.0)),
                ink(stroke(16.0, 3.5, 16.0, 5.0)),
            ];
            if art == Art::BellOff {
                out = struck(out);
            }
            out
        }
        Art::Bluetooth | Art::BluetoothOff | Art::BluetoothConnected => {
            let mut out = path(&[(9.5, 10.5), (21.5, 21.5), (16.0, 27.0), (16.0, 5.0), (21.5, 10.5), (9.5, 21.5)], false);
            if art == Art::BluetoothOff {
                for layer in &mut out {
                    layer.paint = Paint::Faint;
                }
            }
            if art == Art::BluetoothConnected {
                out.push(ink(circle(5.0, 16.0, 2.0)));
                out.push(ink(circle(27.0, 16.0, 2.0)));
            }
            out
        }
        Art::Moon => vec![ink(circle(15.0, 17.0, 12.0)), cut(circle(22.0, 10.0, 10.0))],
        Art::Sun => {
            let mut out = vec![ink(Shape::Ring { cx: 16.0, cy: 16.0, r: 5.5, w: SYMBOL })];
            for k in 0..8 {
                let a = k as f32 * 45.0;
                let (inner, outer) = (on_circle(16.0, 16.0, 9.5, a), on_circle(16.0, 16.0, 12.5, a));
                out.push(ink(stroke(inner.0, inner.1, outer.0, outer.1)));
            }
            out
        }
        Art::Accessibility => vec![
            ink(circle(16.0, 6.0, 3.0)),
            ink(stroke(5.5, 11.5, 26.5, 11.5)),
            ink(stroke(16.0, 11.5, 16.0, 19.0)),
            ink(stroke(16.0, 19.0, 10.5, 28.0)),
            ink(stroke(16.0, 19.0, 21.5, 28.0)),
        ],
        Art::Keyboard => {
            let mut out = outline(2.5, 8.0, 29.5, 24.5, 3.0);
            for x in [8.0, 12.67, 17.33, 22.0] {
                out.push(ink(circle(x + 1.0, 13.5, 1.4)));
            }
            out.push(ink(Shape::Line { x0: 10.5, y0: 18.75, x1: 21.5, y1: 18.75, w: 2.25 }));
            out
        }
        Art::Mouse => {
            let mut out = outline(8.5, 2.5, 23.5, 29.5, 7.5);
            out.push(ink(stroke(16.0, 7.5, 16.0, 11.5)));
            out
        }
        Art::Headphones => vec![
            ink(arc(16.0, 17.0, 11.0, 0.0, 180.0)),
            ink(stroke(5.0, 17.0, 5.0, 19.0)),
            ink(stroke(27.0, 17.0, 27.0, 19.0)),
            ink(rect(3.5, 16.5, 10.0, 27.5, 2.5)),
            ink(rect(22.0, 16.5, 28.5, 27.5, 2.5)),
        ],
        Art::Gamepad => vec![
            ink(rect(2.5, 8.5, 29.5, 25.0, 8.0)),
            cut(Shape::Line { x0: 7.5, y0: 16.75, x1: 13.5, y1: 16.75, w: 2.25 }),
            cut(Shape::Line { x0: 10.5, y0: 13.75, x1: 10.5, y1: 19.75, w: 2.25 }),
            cut(circle(21.0, 14.5, 1.75)),
            cut(circle(24.5, 19.0, 1.75)),
        ],
        Art::Phone => {
            let mut out = vec![ink(rect(8.5, 2.5, 23.5, 29.5, 3.5)), cut(rect(11.25, 5.25, 20.75, 23.5, 1.0))];
            out.push(cut(Shape::Line { x0: 14.5, y0: 26.5, x1: 17.5, y1: 26.5, w: 1.5 }));
            out
        }
        Art::Bridge => vec![
            ink(stroke(5.0, 10.5, 24.0, 10.5)),
            ink(Shape::Poly(vec![(20.5, 5.0), (28.0, 10.5), (20.5, 16.0)])),
            ink(stroke(27.0, 21.5, 8.0, 21.5)),
            ink(Shape::Poly(vec![(11.5, 16.0), (4.0, 21.5), (11.5, 27.0)])),
        ],
        Art::Update => vec![
            ink(arc(16.0, 16.0, 10.5, 25.0, 135.0)),
            ink(Shape::Poly(vec![(2.5, 13.5), (10.0, 13.5), (6.25, 19.0)])),
            ink(arc(16.0, 16.0, 10.5, 205.0, 135.0)),
            ink(Shape::Poly(vec![(22.0, 18.5), (29.5, 18.5), (25.75, 13.0)])),
        ],
        Art::Clock => vec![
            ink(Shape::Ring { cx: 16.0, cy: 16.0, r: 12.5, w: SYMBOL }),
            ink(stroke(16.0, 16.0, 16.0, 9.0)),
            ink(stroke(16.0, 16.0, 21.0, 19.5)),
        ],
        Art::Display => {
            let mut out = screen(3.0, 4.5, 29.0, 22.0);
            out.push(ink(stroke(16.0, 22.0, 16.0, 26.5)));
            out.push(ink(stroke(10.5, 27.5, 21.5, 27.5)));
            out
        }
        Art::Screenshot => {
            let mut out = Vec::new();
            for (x, y, dx, dy) in [(4.0, 4.0, 1.0, 1.0), (28.0, 4.0, -1.0, 1.0), (4.0, 28.0, 1.0, -1.0), (28.0, 28.0, -1.0, -1.0)] {
                out.extend(path(&[(x + 7.0 * dx, y), (x, y), (x, y + 7.0 * dy)], false));
            }
            out.push(ink(Shape::Ring { cx: 16.0, cy: 16.0, r: 5.0, w: SYMBOL }));
            out
        }
        _ => return None,
    })
}
