//! The scan conversion of a TrueType glyph (#904): which pixels a
//! grid-fitted outline turns on, as Windows' rasteriser decides it for a
//! font without smoothing (NONANTIALIASED_QUALITY) and for
//! GetGlyphOutline(GGO_BITMAP), and how dark each is with standard
//! smoothing (ANTIALIASED_QUALITY, GGO_GRAY4_BITMAP).
//!
//! The TrueType rules (Microsoft's "Digitizing Letterform Designs",
//! scan conversion rules 1 to 6, and the SCANTYPE instruction:
//! learn.microsoft.com/typography/opentype/spec/ttch01 and
//! tt_instructions), with what they leave open as measured on Windows:
//!
//! - A pixel is on when its centre is inside the outline or on it. "On
//!   it" is decided where a contour crosses the pixel centres' scan
//!   line: ink starts at the first centre at or after a crossing that
//!   goes up, and ends at the last one at or before a crossing that
//!   goes down. A contour with its ink on its right (clockwise, as
//!   TrueType's outer ones) so keeps the centres on its edges; one with
//!   its ink on its left (a mirrored component's) loses them, the
//!   stretch ending before it starts.
//! - A flat stretch on the scan line counts by the turns into and out
//!   of it: its two ends cross where the contour turns right there (the
//!   stretch borders ink above or below it, of a clockwise contour),
//!   and neither does where it turns left. A flat stretch inside a way
//!   up crosses at its left end, inside a way down at its right end. A
//!   peak without a flat stretch crosses twice, at the same place.
//! - The point between two control points is their middle with the
//!   half 64th rounded up, in the units being scanned.
//! - A curve is cut where it turns back (its highest, lowest, leftmost
//!   and rightmost points), and the new points are whole 64ths, each so
//!   far along from the one before it, to the nearest: a curve's peak is
//!   a whole 64th. Between those a curve shorter than 128 units is
//!   followed exactly, and a centre exactly on it is outside its bend
//!   (inside the ink where the ink bulges, outside where the curve
//!   bulges into it). A longer curve is taken a little further out
//!   (`outside`).
//! - Where the font's programs asked for dropout control (SCANCTRL,
//!   SCANTYPE; `tthint::Outline::dropout`), a piece of the glyph that
//!   passes between two neighbouring pixel centres without covering
//!   either still turns one of them on, unless the other is on already:
//!   the left (or lower) one (rules 0 and 1), or the one nearer its
//!   middle (the "smart" rules 4 and 5; the left or lower one of two as
//!   near). The middle is taken of whole 64ths: a line's crossing to
//!   the nearest (a half away from the line's start), a curve's where
//!   halving the curve in whole 64ths ends (`halved`). The rows are
//!   swept first, left to right, then the columns (for thin horizontal
//!   pieces), each from its top down.
//! - Rules 1 and 5 leave out stubs: the piece must go on both ways, that
//!   is, the outline crosses the other three sides of the square between
//!   those two centres and the two of the next row (or column) twice,
//!   above and below. (The top of an H's stem between two columns is a
//!   stub and stays empty.) A glyph thinner than a pixel, with no centre
//!   inside its extent, keeps its stubs.
//! - A font without programs gets rule 0; SCANTYPE 2, 3, 6 and 7 are no
//!   dropout control.
//! - The bitmap's box is the pixels whose centres are within the
//!   outline's extent (the first one right of its start where there is
//!   none): GetGlyphOutline's gmBlackBox and gmptGlyphOrigin. A contour
//!   of one point (an anchor) is not part of the glyph.
//! - With smoothing the same conversion, dropout rule and all, runs on
//!   the outline four times as large (two and eight times for
//!   GGO_GRAY2_BITMAP and GGO_GRAY8_BITMAP); a pixel's level is how many
//!   of its 16 parts are on, and the box is the pixels those parts are
//!   in.
//!
//! Checked against Windows for the fonts OTW ships
//! (`ttfont/testdata/fontink-windows.txt`, scripts/windows-oracle/fontink.c)
//! and for made-up glyphs that put one thing at a time on a pixel centre
//! (`ttscan/testdata/ttscan1033-windows.txt`,
//! scripts/windows-oracle/ttscan1033.py, and
//! `ttscan/testdata/scan1033-windows.txt`,
//! scripts/windows-oracle/scan1033.py, #1033; and
//! `ttscan/testdata/scan1122-windows.txt`,
//! scripts/windows-oracle/scan1122.py, #1122). Still not Windows': a
//! curve of 128 units or more (two pixels; half a pixel with standard
//! smoothing) with a centre on it or a hair outside its bend. Windows has such a curve a little further out, by an
//! arithmetic that is not known; `outside` is the nearest rule measured
//! (Carlito's @ at 16 is Windows' by it), and
//! `windows_tests::the_third_round_is_windows` holds what it leaves.

#[allow(unused_imports)]
use crate::platform::prelude::*;

/// A glyph's pixels.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bitmap {
    /// The leftmost column, in pixels from the glyph's origin.
    pub left: i32,
    /// One past the top row, in pixels up from the baseline.
    pub top: i32,
    pub width: usize,
    pub height: usize,
    /// Row by row from the top.
    pub bits: Vec<bool>,
}

impl Bitmap {
    pub fn get(&self, column: usize, row: usize) -> bool {
        column < self.width && row < self.height && self.bits[row * self.width + column]
    }

    /// The pixels that are on: columns from the glyph's origin and rows
    /// down from the baseline (the row above it is -1).
    pub fn pixels(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        (0..self.height).flat_map(move |row| (0..self.width).filter(move |&column| self.bits[row * self.width + column]).map(move |column| (self.left + column as i32, row as i32 - self.top)))
    }
}

/// A point in 64ths of a pixel.
type Point = (i64, i64);

/// A piece of a contour: a line, or a quadratic curve with its control
/// point in the middle.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Segment {
    Line(Point, Point),
    Curve(Point, Point, Point),
}

impl Segment {
    /// The same with x and y exchanged, for the sweep of the columns.
    fn turned(self) -> Segment {
        let t = |p: Point| (p.1, p.0);
        match self {
            Segment::Line(a, b) => Segment::Line(t(a), t(b)),
            Segment::Curve(a, c, b) => Segment::Curve(t(a), t(c), t(b)),
        }
    }
}

/// `n / d` to the nearest whole, a half away from zero.
fn nearest(n: i128, d: i128) -> i64 {
    let (n, d) = if d < 0 { (-n, -d) } else { (n, d) };
    (if n >= 0 { (2 * n + d).div_euclid(2 * d) } else { -((-2 * n + d).div_euclid(2 * d)) }) as i64
}

/// A curve cut where it turns back (`t` = `n / d` of the way), each new
/// point a whole 64th: so far along from the one before it, to the
/// nearest.
fn cut(from: Point, control: Point, to: Point, n: i64, d: i64) -> [Segment; 2] {
    let along = |a: i64, b: i64| a + nearest(n as i128 * (b - a) as i128, d as i128);
    let both = |a: Point, b: Point| (along(a.0, b.0), along(a.1, b.1));
    let (first, second) = (both(from, control), both(control, to));
    let middle = both(first, second);
    [Segment::Curve(from, first, middle), Segment::Curve(middle, second, to)]
}

/// A curve as pieces that go one way up or down and one way left or
/// right: cut at its highest or lowest point, then at its leftmost or
/// rightmost.
fn monotone(out: &mut Vec<Segment>, from: Point, control: Point, to: Point) {
    // A control point on the line between the ends: a line.
    let within = |a: i64, c: i64, b: i64| a.min(b) <= c && c <= a.max(b);
    if (control.0 - from.0) * (to.1 - from.1) == (control.1 - from.1) * (to.0 - from.0) && within(from.0, control.0, to.0) && within(from.1, control.1, to.1) {
        out.push(Segment::Line(from, to));
        return;
    }
    let mut pieces = vec![Segment::Curve(from, control, to)];
    for axis in [1, 0] {
        let mut next = Vec::with_capacity(pieces.len() + 1);
        for piece in pieces {
            let Segment::Curve(a, c, b) = piece else { continue };
            let of = |p: Point| if axis == 1 { p.1 } else { p.0 };
            let (bend, lead) = (of(a) - 2 * of(c) + of(b), of(a) - of(c));
            if bend != 0 && lead * bend.signum() > 0 && lead * bend.signum() < bend.abs() {
                next.extend(cut(a, c, b, lead, bend));
            } else {
                next.push(piece);
            }
        }
        pieces = next;
    }
    out.extend(pieces);
}

/// A contour's lines and curves. The point between two control points
/// is their middle, a half 64th rounded up.
fn segments(contour: &[(i32, i32, bool)]) -> Vec<Segment> {
    let count = contour.len();
    let point = |i: usize| (contour[i % count].0 as i64, contour[i % count].1 as i64);
    let middle = |a: Point, b: Point| ((a.0 + b.0 + 1) >> 1, (a.1 + b.1 + 1) >> 1);
    let mut out = Vec::with_capacity(count + 1);
    if count < 2 {
        return out;
    }
    let (start, begin, steps) = match contour.iter().position(|p| p.2) {
        Some(first) => (point(first), first + 1, count - 1),
        None => (middle(point(0), point(count - 1)), 0, count),
    };
    let mut pen = start;
    let mut control: Option<Point> = None;
    for i in 0..steps {
        let (p, on) = (point(begin + i), contour[(begin + i) % count].2);
        match (on, control) {
            (true, Some(c)) => {
                monotone(&mut out, pen, c, p);
                control = None;
                pen = p;
            }
            (true, None) => {
                out.push(Segment::Line(pen, p));
                pen = p;
            }
            (false, Some(c)) => {
                let between = middle(c, p);
                monotone(&mut out, pen, c, between);
                pen = between;
                control = Some(p);
            }
            (false, None) => control = Some(p),
        }
    }
    match control {
        Some(c) => monotone(&mut out, pen, c, start),
        None => out.push(Segment::Line(pen, start)),
    }
    out
}

/// Where a piece crosses a scan line: `whole + part` 64ths, and the
/// whole 64th the smart dropout rules take it for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cross {
    whole: i64,
    /// 0 to 1 (not 1); 0 only where the crossing is the whole 64th.
    part: f64,
    smart: i64,
}

impl Cross {
    fn at(whole: i64) -> Cross {
        Cross { whole, part: 0.0, smart: whole }
    }

    fn ratio(n: i128, d: i128) -> Cross {
        let (n, d) = if d < 0 { (-n, -d) } else { (n, d) };
        let (whole, rest) = (n.div_euclid(d) as i64, n.rem_euclid(d));
        let part = if rest == 0 { 0.0 } else { (rest as f64 / d as f64).min(1.0 - f64::EPSILON) };
        Cross { whole, part, smart: whole }
    }

    fn before(&self, other: &Cross) -> bool {
        (self.whole, self.part) < (other.whole, other.part)
    }

    /// Between two whole 64ths, both counted.
    fn within(&self, from: i64, to: i64) -> bool {
        self.whole >= from && (self.whole < to || (self.whole == to && self.part == 0.0))
    }

    /// The first pixel whose centre is at it or after it, and the one
    /// after it (`at`: a centre on it counts).
    fn pixel_after(&self, at: bool) -> i64 {
        let on_centre = self.part == 0.0 && (self.whole - 32).rem_euclid(64) == 0;
        (self.whole - 32).div_euclid(64) + if on_centre && at { 0 } else { 1 }
    }

    /// The last pixel whose centre is at it or before it.
    fn pixel_before(&self, at: bool) -> i64 {
        let on_centre = self.part == 0.0 && (self.whole - 32).rem_euclid(64) == 0;
        (self.whole - 32).div_euclid(64) - if on_centre && !at { 1 } else { 0 }
    }
}

/// Which stretch of a curve a piece is: all of it, or the one before or
/// after the point where it turns back.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Whole,
    First,
    Second,
}

/// A stretch of a segment that goes one way: up or down.
#[derive(Clone, Copy, Debug)]
struct Piece {
    segment: Segment,
    part: Part,
    up: bool,
}

fn pieces(out: &mut Vec<Piece>, segment: Segment) {
    match segment {
        Segment::Line(a, b) => {
            if a.1 != b.1 {
                out.push(Piece { segment, part: Part::Whole, up: b.1 > a.1 });
            }
        }
        Segment::Curve(a, c, b) => {
            let (bend, lead) = (a.1 - 2 * c.1 + b.1, a.1 - c.1);
            if bend != 0 && lead * bend.signum() > 0 && lead * bend.signum() < bend.abs() {
                out.push(Piece { segment, part: Part::First, up: bend < 0 });
                out.push(Piece { segment, part: Part::Second, up: bend > 0 });
            } else if a.1 != b.1 {
                out.push(Piece { segment, part: Part::Whole, up: b.1 > a.1 });
            }
        }
    }
}

impl Piece {
    /// The x where it starts (None: where its curve turns back).
    fn start(&self) -> Option<i64> {
        match (self.segment, self.part) {
            (Segment::Line(a, _), _) | (Segment::Curve(a, _, _), Part::Whole | Part::First) => Some(a.0),
            _ => None,
        }
    }

    fn end(&self) -> Option<i64> {
        match (self.segment, self.part) {
            (Segment::Line(_, b), _) | (Segment::Curve(_, _, b), Part::Whole | Part::Second) => Some(b.0),
            _ => None,
        }
    }

    /// Where it crosses the scan line `y`, its ends counted.
    fn cross(&self, y: i64) -> Option<Cross> {
        match self.segment {
            Segment::Line(a, b) => {
                if y < a.1.min(b.1) || y > a.1.max(b.1) {
                    return None;
                }
                let (run, rise) = ((b.0 - a.0) as i128, (b.1 - a.1) as i128);
                let mut cross = Cross::ratio(a.0 as i128 * rise + (y - a.1) as i128 * run, rise);
                cross.smart = a.0 + nearest(run * (y - a.1) as i128, rise);
                Some(cross)
            }
            Segment::Curve(a, c, b) => self.cross_curve(a, c, b, y),
        }
    }

    fn cross_curve(&self, a: Point, c: Point, b: Point, y: i64) -> Option<Cross> {
        let between = |p: i64, q: i64| y >= p.min(q) && y <= p.max(q);
        let (bend, lead) = (a.1 - 2 * c.1 + b.1, a.1 - c.1);
        // y(t) = a.1 - 2 lead t + bend t^2; the roots are
        // (lead -+ sqrt(under)) / bend.
        let under = lead as i128 * lead as i128 - bend as i128 * (a.1 - y) as i128;
        let reached = match self.part {
            Part::Whole => between(a.1, b.1),
            Part::First => under >= 0 && if self.up { y >= a.1 } else { y <= a.1 },
            Part::Second => under >= 0 && if self.up { y <= b.1 } else { y >= b.1 },
        };
        if !reached {
            return None;
        }
        if y == a.1 && self.part != Part::Second {
            return Some(Cross::at(a.0));
        }
        if y == b.1 && self.part != Part::First {
            return Some(Cross::at(b.0));
        }
        let (bend_x, lead_x) = ((a.0 - 2 * c.0 + b.0) as i128, 2 * (c.0 - a.0) as i128);
        // x(t) for t = n / d, where that is a ratio.
        let exact = |n: i128, d: i128| Cross::ratio(a.0 as i128 * d * d + lead_x * n * d + bend_x * n * n, d * d);
        let under = under.max(0);
        let mut cross = if bend == 0 {
            exact((a.1 - y) as i128, 2 * lead as i128)
        } else {
            // The later root is the one after the turn; of a piece
            // without one, the root on its side of the turn.
            let later = match self.part {
                Part::First => false,
                Part::Second => true,
                Part::Whole => lead * bend.signum() <= 0,
            };
            let sign = if later == (bend > 0) { 1 } else { -1 };
            let mut root = (under as f64).sqrt() as i128;
            while root * root > under {
                root -= 1;
            }
            while (root + 1) * (root + 1) <= under {
                root += 1;
            }
            if root * root == under {
                exact(lead as i128 + sign * root, bend as i128)
            } else {
                let t = (lead as f64 + sign as f64 * (under as f64).sqrt()) / bend as f64;
                let x = (bend_x as f64 * t + lead_x as f64) * t + a.0 as f64;
                let whole = x.floor();
                Cross { whole: whole as i64, part: (x - whole).min(1.0 - f64::EPSILON), smart: 0 }
            }
        };
        // A pixel centre exactly on the curve is outside its bend (on its
        // control point's side): the curve is taken a hair towards its
        // chord. A long curve is taken a little the other way (`outside`),
        // past a centre that is on it or just outside it.
        let before = 64 * (cross.whole - 32).div_euclid(64) + 32;
        let centre = if cross.whole - before < 32 { before } else { before + 64 };
        let turn = bend_x * (c.1 - a.1) as i128 - bend as i128 * (c.0 - a.0) as i128;
        let on = cross.part == 0.0 && cross.whole == centre;
        // (Within 0.03 of a 64th, as far as it is measured: a flat or
        // thin curve has a wide band of small `q`, and there Windows is
        // with the curve, ttscan1033.py's `c-sym-*--2`.)
        let near = ((cross.whole - centre) as f64 + cross.part).abs() < 0.03;
        if turn != 0 && near {
            match outside(a, c, b, (centre, y)) {
                // To the chord's side of the centre.
                Some(false) if on => {
                    if (turn > 0) == self.up {
                        cross.part = f64::MIN_POSITIVE;
                    } else {
                        cross.whole -= 1;
                        cross.part = 1.0 - f64::EPSILON;
                    }
                }
                // To the other side of it.
                Some(true) => {
                    if (turn > 0) == self.up {
                        cross.whole = centre - 1;
                        cross.part = 1.0 - f64::EPSILON;
                    } else {
                        cross.whole = centre;
                        cross.part = f64::MIN_POSITIVE;
                    }
                }
                _ => {}
            }
        }
        // The smart rules' whole 64th is not the crossing rounded: the
        // rasteriser halves the curve in whole 64ths until a middle is
        // on the scan line (`halved`), which can be nearly two 64ths
        // off. (A piece that turns back, or one the halving does not
        // settle: the crossing cut off.)
        cross.smart = match self.part {
            Part::Whole => halved(a, c, b, y),
            _ => None,
        }
        .unwrap_or(cross.whole);
        Some(cross)
    }
}

/// Whether Windows takes the curve `a`, `c`, `b` to pass a pixel's
/// centre `p` on the far side from its chord, for a centre that is on the
/// curve or outside its bend; None for a centre inside the bend, where
/// Windows and the curve agree (#1122, `scan1122.py`: 10600 probes).
///
/// With `q = u^2 - r v` (`u = bend x p`, `v = lead x p`,
/// `r = bend x lead`, `p` from the curve's start: 0 on the curve,
/// positive outside its bend) a curve shorter than 128 units both ways
/// is followed exactly, and a centre on it (`q` = 0) is outside. A
/// longer one is not: Windows has it up to about 8192 of `q` further
/// out, evenly spread (a small part of a hundredth of a 64th), so
/// that a centre on it is mostly inside the bend, and one a hair outside
/// too. Where the curve's numbers are round in binary Windows is exact
/// again. By what arithmetic is not known: none of the shifted and
/// rounded forms of `q`, of its terms or of the curve halved fits. What
/// is kept here is the nearest rule measured: the curve is exact where
/// `r` is a multiple of 32; where it is not, a centre on the curve or
/// outside it by less than 1024 of `q` is inside. That is Windows' for
/// 4995 of the 5549 probes with a centre on a curve of 128 units or more
/// (2811 with the exact curve), and for 160 of the 174 with one that far
/// outside a curve of 128 to 511 units. Further out (to 8192) Windows
/// has the centre inside for some and not for others, and curves of 512
/// units and more are off either way, by more than is measured.
fn outside(a: Point, c: Point, b: Point, p: Point) -> Option<bool> {
    let (bend, lead) = (((a.0 - 2 * c.0 + b.0) as i128, (a.1 - 2 * c.1 + b.1) as i128), (2 * (c.0 - a.0) as i128, 2 * (c.1 - a.1) as i128));
    let (x, y) = ((p.0 - a.0) as i128, (p.1 - a.1) as i128);
    let (u, v, r) = (bend.1 * x - bend.0 * y, lead.1 * x - lead.0 * y, bend.0 * lead.1 - bend.1 * lead.0);
    let q = u * u - r * v;
    if q < 0 {
        return None;
    }
    let long = (b.0 - a.0).abs().max((b.1 - a.1).abs()) >= 128;
    Some(long && r % 32 != 0 && q < 1024)
}

/// Where the smart dropout rules take a curve to cross the scan line
/// `y`, as Windows finds it (#1033, `scan1033.py`'s `s-` probes: ten
/// curves against a flat edge moved a 64th at a time): the curve is
/// halved in whole 64ths, the new control points the middles cut off
/// (`(p + q) >> 1`) and the new point `(p + 2 q + r + 1) >> 2`, keeping
/// the half the scan line is in, until a new point is on the scan line;
/// its x is the crossing. The cut-off middles pull it off the curve:
/// Carlito's & at 13 pixels has curves crossing a column at 94.67 and
/// 35.65, taken for 94 and 34, so that the stretch between them has its
/// middle on the boundary and not above it.
fn halved(a: Point, c: Point, b: Point, y: i64) -> Option<i64> {
    let (mut from, mut control, mut to) = (a, c, b);
    for _ in 0..64 {
        let middle = ((from.0 + 2 * control.0 + to.0 + 1) >> 2, (from.1 + 2 * control.1 + to.1 + 1) >> 2);
        if middle.1 == y {
            return Some(middle.0);
        }
        if (middle.1 > y) == (to.1 > from.1) {
            control = ((from.0 + control.0) >> 1, (from.1 + control.1) >> 1);
            to = middle;
        } else {
            control = ((control.0 + to.0) >> 1, (control.1 + to.1) >> 1);
            from = middle;
        }
    }
    None
}

/// A stretch of a contour that goes one way, up or down: one crossing
/// of every scan line it reaches.
struct Run {
    /// Ink starts at its crossing (it ends at the others').
    on: bool,
    pieces: Vec<Piece>,
    /// The scan lines of its first and last points, where those do not
    /// count (the contour turns away from the ink there).
    not_first: Option<i64>,
    not_last: Option<i64>,
    low: i64,
    high: i64,
}

impl Run {
    fn cross(&self, y: i64) -> Option<Cross> {
        if y < self.low || y > self.high || self.not_first == Some(y) || self.not_last == Some(y) {
            return None;
        }
        // With a flat stretch inside it, the end on the ink's side.
        let mut found: Option<Cross> = None;
        for piece in &self.pieces {
            let Some(cross) = piece.cross(y) else { continue };
            found = match found {
                Some(have) if cross.before(&have) != self.on => Some(have),
                _ => Some(cross),
            };
        }
        found
    }
}

/// The runs of the contours. `turned`: the contours have x and y
/// exchanged (the columns' sweep), which mirrors them.
fn runs(contours: &[Vec<Segment>], turned: bool) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for contour in contours {
        let mut all = Vec::new();
        for &segment in contour {
            pieces(&mut all, if turned { segment.turned() } else { segment });
        }
        let count = all.len();
        let Some(first) = (0..count).find(|&i| all[i].up != all[(i + count - 1) % count].up) else { continue };
        let begin = out.len();
        for k in 0..count {
            let piece = all[(first + k) % count];
            let (y0, y1) = match piece.segment {
                Segment::Line(a, b) => (a.1.min(b.1), a.1.max(b.1)),
                Segment::Curve(a, c, b) => (a.1.min(b.1).min(c.1), a.1.max(b.1).max(c.1)),
            };
            match out.last_mut() {
                Some(run) if k != 0 && run.pieces.last().is_some_and(|p: &Piece| p.up == piece.up) => {
                    run.low = run.low.min(y0);
                    run.high = run.high.max(y1);
                    run.pieces.push(piece);
                }
                _ => out.push(Run { on: piece.up != turned, pieces: vec![piece], not_first: None, not_last: None, low: y0, high: y1 }),
            }
        }
        // Where two runs meet over a flat stretch, its two ends count
        // when the contour turns right there (the stretch borders the
        // ink of a contour with its ink on the right), and neither does
        // when it turns left. A peak without a flat stretch counts
        // twice.
        let made = out.len() - begin;
        for i in 0..made {
            let (a, b) = (begin + i, begin + (i + 1) % made);
            let (last, next) = (*out[a].pieces.last().unwrap(), out[b].pieces[0]);
            let (Some(from), Some(to)) = (last.end(), next.start()) else { continue };
            if from == to || ((to > from) == last.up) != turned {
                continue;
            }
            let end_y = |piece: &Piece, start: bool| match piece.segment {
                Segment::Line(p, q) => if start { p.1 } else { q.1 },
                Segment::Curve(p, _, q) => if start { p.1 } else { q.1 },
            };
            out[a].not_last = Some(end_y(&last, false));
            out[b].not_first = Some(end_y(&next, true));
        }
    }
    out
}

/// A stretch of ink along a scan line: from where a contour turns it
/// on to where one turns it off.
struct Span {
    on: Cross,
    off: Cross,
}

/// The stretches of a scan line: the crossings that turn ink on, in
/// order, each with the one that turns it off.
fn spans(runs: &[Run], y: i64) -> Vec<Span> {
    let (mut ons, mut offs): (Vec<Cross>, Vec<Cross>) = (Vec::new(), Vec::new());
    for run in runs {
        if let Some(cross) = run.cross(y) {
            if run.on { ons.push(cross) } else { offs.push(cross) }
        }
    }
    let order = |a: &Cross, b: &Cross| (a.whole, a.part).partial_cmp(&(b.whole, b.part)).unwrap_or(core::cmp::Ordering::Equal);
    ons.sort_by(order);
    offs.sort_by(order);
    ons.into_iter().zip(offs).map(|(on, off)| Span { on, off }).collect()
}

/// How many runs cross the scan line `at` between `from` and `to`.
fn crossings(runs: &[Run], at: i64, from: i64, to: i64) -> usize {
    runs.iter().filter(|run| run.cross(at).is_some_and(|x| x.within(from, to))).count()
}

/// The pixels a stretch covers, first and last: those with their
/// centres in it, or on its ends. (A stretch that ends before it
/// starts, as a contour with its ink on the left makes, keeps the
/// centres strictly between.)
fn covered(span: &Span) -> (i64, i64) {
    if span.off.before(&span.on) {
        (span.off.pixel_after(false), span.on.pixel_before(false))
    } else {
        (span.on.pixel_after(true), span.off.pixel_before(true))
    }
}

/// The pixel a stretch turns on by a dropout rule: `(pixel, the one
/// after the stretch, the one before it)`. None when it covers a centre,
/// spans more than the gap between two, or is a stub the rule leaves
/// out. `across`: the runs of the other sweep.
/// `work`: how many runs may still be looked at for the glyph.
fn dropout(mode: u8, span: &Span, runs: &[Run], across: &[Run], y: i64, thin: bool, work: &mut usize) -> Option<(i64, i64, i64)> {
    let (first, last) = covered(span);
    if first != last + 1 {
        return None;
    }
    *work = work.saturating_sub(runs.len() + across.len());
    if *work == 0 {
        return None;
    }
    if mode & 1 != 0 && !thin {
        // The two centres it passes between, and whether the outline
        // goes on past the square between them and the next line's two.
        let (a, b) = (64 * last + 32, 64 * first + 32);
        let goes_on = |far: i64, low: i64| crossings(runs, far, a, b) + crossings(across, a, low, low + 64) + crossings(across, b, low, low + 64) >= 2;
        if !goes_on(y + 64, y) || !goes_on(y - 64, y - 64) {
            return None;
        }
    }
    // The smart rules: the centre nearer the middle of the stretch, its
    // two ends as whole 64ths; the one before of two as near.
    let pixel = if mode & 4 != 0 && span.on.smart + span.off.smart > 128 * first { first } else { last };
    Some((pixel, first, last))
}

/// The pixels along one way within an extent in 26.6: those whose
/// centres it holds; the one after its start where it holds none.
fn extent(min: i32, max: i32) -> (i32, i32, bool) {
    let (first, end) = ((min + 31) >> 6, (max + 32) >> 6);
    if end > first {
        (first, end, false)
    } else {
        (first, first + 1, true)
    }
}

/// Pieces of an outline looked at while scanning it, at most: about a
/// second's worth.
const WORK: usize = 1 << 28;

/// Whether an outline is close enough to its origin to be made up to 32
/// times as large (`smooth`, `ttfont::subpixel`).
pub(crate) fn can_grow(contours: &[Vec<(i32, i32, bool)>]) -> bool {
    contours.iter().flatten().all(|&(x, y, _)| x.unsigned_abs().max(y.unsigned_abs()) <= 1 << 25)
}

/// The pixels of an outline (contours of 26.6 pixel points, y up, from
/// the glyph's origin), with the dropout rule its font asked for. None
/// for no outline.
pub fn scan(contours: &[Vec<(i32, i32, bool)>], rule: Option<u8>) -> Option<Bitmap> {
    let points = || contours.iter().filter(|c| c.len() > 1).flatten();
    let (min_x, max_x) = (points().map(|p| p.0).min()?, points().map(|p| p.0).max()?);
    let (min_y, max_y) = (points().map(|p| p.1).min()?, points().map(|p| p.1).max()?);
    // (Further out than 32-bit pixels count: not an outline, #2473.)
    if [min_x, max_x, min_y, max_y].iter().any(|v| v.unsigned_abs() > 1 << 30) {
        return None;
    }
    let ((left, right, thin_x), (bottom, top, thin_y)) = (extent(min_x, max_x), extent(min_y, max_y));
    let (width, height) = ((right - left) as usize, (top - bottom) as usize);
    // Every scan line looks at every piece of the outline: 16,000 of them
    // over the largest box, no more.
    if width > 8192 || height > 8192 || points().count() * (width + height) > WORK {
        return None;
    }
    let mut work = WORK;
    let mut bitmap = Bitmap { left, top, width, height, bits: vec![false; width * height] };
    let outline: Vec<Vec<Segment>> = contours.iter().filter(|c| c.len() > 1).map(|c| segments(c)).collect();
    let rows = runs(&outline, false);
    let columns = runs(&outline, true);
    let index = |column: i64, row: i64| (column >= left as i64 && column < right as i64 && row >= bottom as i64 && row < top as i64).then(|| (top as i64 - 1 - row) as usize * width + (column - left as i64) as usize);
    for row in bottom as i64..top as i64 {
        let y = 64 * row + 32;
        let stretches = spans(&rows, y);
        for span in &stretches {
            let (first, last) = covered(span);
            for column in first.max(left as i64)..=last.min(right as i64 - 1) {
                if let Some(i) = index(column, row) {
                    bitmap.bits[i] = true;
                }
            }
        }
        let Some(mode) = rule else { continue };
        for span in &stretches {
            let Some((mut pixel, first, last)) = dropout(mode, span, &rows, &columns, y, thin_x, &mut work) else { continue };
            // Not outside the box: the one inside it.
            if pixel < left as i64 {
                pixel = first;
            } else if pixel >= right as i64 {
                pixel = last;
            }
            let other = if pixel == first { last } else { first };
            if index(other, row).is_some_and(|i| bitmap.bits[i]) {
                continue;
            }
            if let Some(i) = index(pixel, row) {
                bitmap.bits[i] = true;
            }
        }
    }
    // The columns, for what passes between two rows' centres: each from
    // its top down.
    if let Some(mode) = rule {
        for column in left as i64..right as i64 {
            let x = 64 * column + 32;
            for span in spans(&columns, x).iter().rev() {
                let Some((mut pixel, first, last)) = dropout(mode, span, &columns, &rows, x, thin_y, &mut work) else { continue };
                if pixel < bottom as i64 {
                    pixel = first;
                } else if pixel >= top as i64 {
                    pixel = last;
                }
                let other = if pixel == first { last } else { first };
                if index(column, other).is_some_and(|i| bitmap.bits[i]) {
                    continue;
                }
                if let Some(i) = index(column, pixel) {
                    bitmap.bits[i] = true;
                }
            }
        }
    }
    Some(bitmap)
}

/// A glyph's pixels and how many of each one's parts are on: a pixel has
/// 1 part without smoothing, 16 with standard smoothing (and 4 or 64 for
/// GGO_GRAY2_BITMAP and GGO_GRAY8_BITMAP).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Levels {
    pub left: i32,
    /// One past the top row, in pixels up from the baseline.
    pub top: i32,
    pub width: usize,
    pub height: usize,
    /// The parts a pixel has.
    pub full: u8,
    /// 0 to `full`, row by row from the top.
    pub levels: Vec<u8>,
}

impl Levels {
    /// The pixels with ink and their levels (1 to `full`): columns from
    /// the glyph's origin and rows down from the baseline.
    pub fn pixels(&self) -> impl Iterator<Item = (i32, i32, u8)> + '_ {
        (0..self.height).flat_map(move |row| (0..self.width).map(move |column| (self.left + column as i32, row as i32 - self.top, self.levels[row * self.width + column]))).filter(|p| p.2 != 0)
    }

    /// The pixels mirrored about the glyph's origin: across (x) and up
    /// the page (y).
    pub fn mirrored(self, x: bool, y: bool) -> Levels {
        let (w, h) = (self.width, self.height);
        let levels = (0..h)
            .flat_map(|row| {
                let from = if y { h - 1 - row } else { row };
                let line = &self.levels[from * w..(from + 1) * w];
                (0..w).map(move |column| line[if x { w - 1 - column } else { column }])
            })
            .collect();
        Levels {
            left: if x { -(self.left + w as i32) } else { self.left },
            top: if y { h as i32 - self.top } else { self.top },
            width: w,
            height: h,
            full: self.full,
            levels,
        }
    }

    /// The rows between `bottom` and `top` (pixels up from the
    /// baseline): Windows cuts a glyph off at its font's ascent and
    /// descent.
    pub fn clipped(self, bottom: i32, top: i32) -> Levels {
        let (above, below) = ((self.top - top).clamp(0, self.height as i32) as usize, (bottom - (self.top - self.height as i32)).clamp(0, self.height as i32) as usize);
        if above + below == 0 || above + below >= self.height {
            return self;
        }
        let height = self.height - above - below;
        Levels { left: self.left, top: self.top - above as i32, width: self.width, height, full: self.full, levels: self.levels[above * self.width..(above + height) * self.width].to_vec() }
    }

    /// A pixel wider, each pixel also what its left neighbour has: a
    /// face made bold.
    pub fn bolder(&self) -> Levels {
        let width = self.width + 1;
        let mut levels = vec![0u8; width * self.height];
        for row in 0..self.height {
            for column in 0..width {
                let own = if column < self.width { self.levels[row * self.width + column] } else { 0 };
                let before = if column > 0 { self.levels[row * self.width + column - 1] } else { 0 };
                levels[row * width + column] = (own + before).min(self.full);
            }
        }
        Levels { left: self.left, top: self.top, width, height: self.height, full: self.full, levels }
    }
}

/// The levels of an outline: `scan` of the outline `parts` times as
/// large (1, 2, 4 or 8), counted per pixel. The box is the pixels its
/// parts are in.
pub fn smooth(contours: &[Vec<(i32, i32, bool)>], rule: Option<u8>, parts: i32) -> Option<Levels> {
    let parts = parts.clamp(1, 8);
    if !can_grow(contours) {
        return None;
    }
    let larger: Vec<Vec<(i32, i32, bool)>> = contours.iter().map(|c| c.iter().map(|&(x, y, on)| (x * parts, y * parts, on)).collect()).collect();
    let fine = scan(&larger, rule)?;
    let (left, right) = (fine.left.div_euclid(parts), (fine.left + fine.width as i32 + parts - 1).div_euclid(parts));
    let (bottom, top) = ((fine.top - fine.height as i32).div_euclid(parts), (fine.top + parts - 1).div_euclid(parts));
    let (width, height) = ((right - left) as usize, (top - bottom) as usize);
    let mut levels = vec![0u8; width * height];
    for (x, y) in fine.pixels() {
        // (`pixels` counts rows down from the baseline.)
        let (column, row) = (x.div_euclid(parts) - left, y.div_euclid(parts) + top);
        levels[row as usize * width + column as usize] += 1;
    }
    Some(Levels { left, top, width, height, full: (parts * parts) as u8, levels })
}

#[cfg(test)]
mod windows_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(bitmap: &Bitmap) -> Vec<String> {
        (0..bitmap.height).map(|row| (0..bitmap.width).map(|column| if bitmap.get(column, row) { '#' } else { '.' }).collect()).collect()
    }

    /// A box of lines, clockwise as TrueType's outer contours are: (x0,
    /// y0) to (x1, y1) in 64ths of a pixel.
    fn square(x0: i32, y0: i32, x1: i32, y1: i32) -> Vec<(i32, i32, bool)> {
        vec![(x0, y0, true), (x0, y1, true), (x1, y1, true), (x1, y0, true)]
    }

    #[test]
    fn a_pixel_is_on_when_its_centre_is_inside_or_on_the_outline() {
        // From 0.5 to 2.5 pixels: the centres of pixels 0, 1 and 2 are on
        // it or inside.
        let bitmap = scan(&[square(32, 0, 160, 64)], None).unwrap();
        assert_eq!((bitmap.left, bitmap.top, bitmap.width, bitmap.height), (0, 1, 3, 1));
        assert_eq!(rows(&bitmap), ["###"]);
        // From 0.6 to 2.4: pixel 1 alone.
        let bitmap = scan(&[square(39, 0, 154, 128)], None).unwrap();
        assert_eq!((bitmap.left, bitmap.top, bitmap.width, bitmap.height), (1, 2, 1, 2));
        assert_eq!(rows(&bitmap), ["#", "#"]);
        assert_eq!(bitmap.pixels().collect::<Vec<_>>(), [(1, -2), (1, -1)]);
        assert_eq!(scan(&[], None), None);
    }

    #[test]
    fn a_contour_with_its_ink_on_the_left_loses_the_centres_on_its_edges() {
        // Edges through the centres of pixels 0 and 2, both ways.
        assert_eq!(rows(&scan(&[square(32, 32, 160, 160)], None).unwrap()), ["###", "###", "###"]);
        let turned: Vec<(i32, i32, bool)> = square(32, 32, 160, 160).into_iter().rev().collect();
        assert_eq!(rows(&scan(&[turned], None).unwrap()), ["...", ".#.", "..."]);
    }

    #[test]
    fn a_flat_stretch_on_a_scan_line_counts_where_the_contour_turns_right() {
        // A step whose tread runs along row 1's centres from 1.5 to 3.5
        // pixels: the ink is below it, the tread's pixels are on.
        let step = vec![(0, 0, true), (0, 160, true), (96, 160, true), (96, 96, true), (224, 96, true), (224, 0, true)];
        assert_eq!(rows(&scan(&[step.clone()], None).unwrap()), ["##..", "####", "####"]);
        // The other way round, the tread and the edges on centres are
        // out.
        let turned: Vec<(i32, i32, bool)> = step.into_iter().rev().collect();
        assert_eq!(rows(&scan(&[turned], None).unwrap()), ["....", "#...", "###."]);
        // A peak on a centre is on with nothing else of its row.
        let peak = vec![(0, 0, true), (96, 96, true), (192, 0, true)];
        assert_eq!(rows(&scan(&[peak], None).unwrap()), [".#.", "###"]);
    }

    #[test]
    fn the_point_between_two_control_points_is_rounded_up() {
        let contour = [(0, 0, true), (1, 10, false), (2, 21, false), (30, 30, true)];
        assert_eq!(segments(&contour)[..2], [Segment::Curve((0, 0), (1, 10), (2, 16)), Segment::Curve((2, 16), (2, 21), (30, 30))]);
        let contour = [(0, 0, true), (-1, -10, false), (-2, -21, false), (-30, -30, true)];
        assert_eq!(segments(&contour)[..2], [Segment::Curve((0, 0), (-1, -10), (-1, -15)), Segment::Curve((-1, -15), (-2, -21), (-30, -30))]);
    }

    #[test]
    fn a_curves_peak_is_a_whole_64th() {
        // The curve's top is at 96.5 64ths, above row 1's centre line
        // (96) by half a 64th; cut there, the peak is at 96, on the
        // centre of pixel 1.
        let arc = vec![(0, 0, true), (96, 193, false), (192, 0, true)];
        assert_eq!(segments(&arc)[..2], [Segment::Curve((0, 0), (48, 97), (96, 96)), Segment::Curve((96, 96), (144, 96), (192, 0))]);
        assert_eq!(rows(&scan(&[arc], None).unwrap()), ["...", ".#.", "###"]);
        // From 95.5 it goes to 95: under the centre.
        let arc = vec![(0, 0, true), (96, 191, false), (192, 0, true)];
        assert_eq!(rows(&scan(&[arc], None).unwrap()), ["...", "...", "###"]);
        // A control point on the line between the ends: a line.
        assert_eq!(segments(&[(0, 0, true), (10, 10, false), (30, 30, true)])[0], Segment::Line((0, 0), (30, 30)));
    }

    #[test]
    fn a_hole_is_left_out() {
        let hole: Vec<(i32, i32, bool)> = square(64, 64, 192, 192).into_iter().rev().collect();
        let bitmap = scan(&[square(0, 0, 256, 256), hole], None).unwrap();
        assert_eq!(rows(&bitmap), ["####", "#..#", "#..#", "####"]);
    }

    #[test]
    fn a_curve_is_followed() {
        // A quarter disc about the origin: up 4 pixels, then one curve
        // (its control point at (4, 4)) down to (4, 0).
        let disc = vec![(0, 0, true), (0, 256, true), (256, 256, false), (256, 0, true)];
        let bitmap = scan(&[disc], None).unwrap();
        assert_eq!(rows(&bitmap), ["##..", "###.", "####", "####"]);
    }

    /// The whole 64th the smart rules take a curve's crossing for, as
    /// Windows gave it for ten curves crossing a column (`scan1033.py`'s
    /// `s-` probes; the column is the scan line here, so x and y are
    /// swapped), the same from either end, and far from the nearest:
    /// the two of Carlito's & cross at 94.67 and 35.65.
    #[test]
    fn a_curves_smart_crossing_is_where_halving_it_ends() {
        let measured = [
            ((300, 68), (336, 81), (363, 103), 94),
            ((303, 68), (339, 81), (366, 103), 92),
            ((316, 19), (365, 38), (403, 71), 34),
            ((319, 19), (368, 38), (406, 71), 33),
            ((290, 110), (330, 100), (410, 50), 82),
            ((300, 120), (372, 60), (400, 40), 76),
            ((280, 70), (340, 70), (420, 110), 81),
            ((280, 60), (370, 100), (420, 100), 87),
            ((270, 60), (352, 120), (434, 90), 97),
            ((330, 20), (350, 60), (380, 150), 72),
        ];
        for (a, c, b, windows) in measured {
            let turned = |p: (i64, i64)| (p.1, p.0);
            assert_eq!(halved(turned(a), turned(c), turned(b), 352), Some(windows), "{a:?} {c:?} {b:?}");
            assert_eq!(halved(turned(b), turned(c), turned(a), 352), Some(windows), "{a:?} {c:?} {b:?} backwards");
        }
        // A middle on the scan line at once; and a scan line no middle
        // comes to (the curve's end) is left to the crossing itself.
        assert_eq!(halved((0, 0), (10, 10), (40, 20), 10), Some(15));
        assert_eq!(halved((0, 0), (10, 10), (40, 20), 20), None);
    }

    /// A bar under the glyph, so that the box is 5 pixels wide from -1.
    fn floor() -> Vec<(i32, i32, bool)> {
        square(-64, -128, 256, -64)
    }

    #[test]
    fn a_stem_between_two_centres_turns_a_pixel_on_with_dropout_control() {
        // A stem from 0.61 to 0.91 pixels, 3 high: between the centres of
        // pixels 0 and 1.
        let with = |stem: Vec<(i32, i32, bool)>, rule: Option<u8>| rows(&scan(&[stem, floor()], rule).unwrap());
        let stem = || square(39, 0, 58, 192);
        assert_eq!(with(stem(), None), [".....", ".....", ".....", ".....", "#####"], "no centre covered");
        // The left one of the two; the one nearer its middle is the same.
        assert_eq!(with(stem(), Some(0)), [".#...", ".#...", ".#...", ".....", "#####"]);
        assert_eq!(with(stem(), Some(4)), [".#...", ".#...", ".#...", ".....", "#####"]);
        // From 1.09 to 1.41: nearer pixel 1's centre.
        let right = || square(70, 0, 90, 192);
        assert_eq!(with(right(), Some(0)), [".#...", ".#...", ".#...", ".....", "#####"]);
        assert_eq!(with(right(), Some(4)), ["..#..", "..#..", "..#..", ".....", "#####"]);
        // As near both (40 and 88 64ths, about 64): the left one; a 64th
        // further right, the right one.
        assert_eq!(with(square(40, 0, 88, 192), Some(4)), [".#...", ".#...", ".#...", ".....", "#####"]);
        assert_eq!(with(square(41, 0, 88, 192), Some(4)), ["..#..", "..#..", "..#..", ".....", "#####"]);
    }

    #[test]
    fn a_thin_bar_between_two_rows_is_found_by_the_columns() {
        // A bar from 0.59 to 0.91 pixels up, 3 wide.
        let bar = square(0, 38, 192, 58);
        assert_eq!(rows(&scan(&[bar.clone()], None).unwrap()), ["..."]);
        assert_eq!(rows(&scan(&[bar], Some(0)).unwrap()), ["###"]);
    }

    #[test]
    fn a_stub_is_left_out_by_the_rules_that_exclude_them() {
        // An H whose stems lie between two columns' centres (0.69 to 1.44
        // and 4.58 to 5.33 pixels), 6 high with its bar from 3 to 4: as
        // Liberation Sans' at 8 pixels on Windows.
        let h = vec![
            (293, 0, true),
            (293, 192, true),
            (92, 192, true),
            (92, 0, true),
            (44, 0, true),
            (44, 384, true),
            (92, 384, true),
            (92, 256, true),
            (293, 256, true),
            (293, 384, true),
            (341, 384, true),
            (341, 0, true),
        ];
        // With stubs the stems are whole.
        assert_eq!(rows(&scan(&[h.clone()], Some(4)).unwrap()), ["#..#", "#..#", "####", "#..#", "#..#", "#..#"]);
        // Without, their ends stay empty: nothing goes on above the top
        // row or below the bottom one.
        assert_eq!(rows(&scan(&[h.clone()], Some(5)).unwrap()), ["....", "#..#", "####", "#..#", "#..#", "...."]);
        assert_eq!(rows(&scan(&[h], Some(1)).unwrap()), ["....", "#..#", "####", "#..#", "#..#", "...."]);
        // A slanted stroke's end is no stub where the outline leaves the
        // square through its side.
        let slash = vec![(92, 0, true), (318, 384, true), (357, 384, true), (131, 0, true)];
        assert_eq!(rows(&scan(&[slash], Some(5)).unwrap()), ["...#.", "...#.", "..#..", "..#..", ".#...", ".#..."]);
    }

    #[test]
    fn a_glyph_thinner_than_a_pixel_is_one_column_and_keeps_its_stubs() {
        // An I from 0.67 to 1.42 pixels: no column's centre is inside.
        // Its box is the column after its start, and every row is on,
        // the first and the last too.
        let stem = scan(&[square(43, 0, 91, 384)], Some(5)).unwrap();
        assert_eq!((stem.left, stem.width, rows(&stem)), (1, 1, vec!["#".to_string(); 6]));
        // A contour of one point is not part of the glyph.
        let with_anchor = scan(&[vec![(400, 900, true)], square(43, 0, 91, 384)], Some(5)).unwrap();
        assert_eq!(with_anchor, stem);
    }

    #[test]
    fn smoothing_counts_the_sixteen_parts_of_a_pixel() {
        // From 0.25 to 1.5 pixels wide and 1 high: all 16 parts of pixel
        // 0 right of its first quarter (12), and the left half of pixel 1.
        let levels = smooth(&[square(16, 0, 96, 64)], None, 4).unwrap();
        assert_eq!((levels.left, levels.top, levels.width, levels.height, levels.full), (0, 1, 2, 1, 16));
        assert_eq!(levels.levels, [12, 8]);
        assert_eq!(levels.pixels().collect::<Vec<_>>(), [(0, -1, 12), (1, -1, 8)]);
        // A sliver that reaches no part's centre leaves the pixel out of
        // the box: 1/16 of a pixel into pixel 2.
        let levels = smooth(&[square(64, 0, 132, 64)], None, 4).unwrap();
        assert_eq!((levels.left, levels.width, levels.levels.clone()), (1, 1, vec![16]));
        assert_eq!(levels.bolder().levels, [16, 16]);
        // GGO_GRAY8_BITMAP's 64 parts.
        assert_eq!(smooth(&[square(16, 0, 96, 64)], None, 8).unwrap().levels, [48, 32]);
    }

    #[test]
    fn a_bolder_glyph_is_a_pixel_wider_and_a_tall_one_is_cut_off() {
        let levels = smooth(&[square(0, 0, 64, 128)], None, 1).unwrap();
        assert_eq!((levels.left, levels.top, levels.width, levels.height, levels.full, levels.levels.clone()), (0, 2, 1, 2, 1, vec![1, 1]));
        let bolder = levels.bolder();
        assert_eq!((bolder.left, bolder.top, bolder.width, bolder.levels.clone()), (0, 2, 2, vec![1; 4]));
        // Cut off at an ascent of 1: the lower row is left.
        let cut = levels.clone().clipped(-3, 1);
        assert_eq!((cut.top, cut.height, cut.levels.clone()), (1, 1, vec![1]));
        assert_eq!(levels.clone().clipped(-3, 5), levels);
    }
}
