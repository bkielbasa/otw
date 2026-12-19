//! The scan conversion of a TrueType glyph (#904): which pixels a
//! grid-fitted outline turns on, as Windows' rasteriser decides it for a
//! font without smoothing (NONANTIALIASED_QUALITY) and for
//! GetGlyphOutline(GGO_BITMAP), and how dark each is with standard
//! smoothing (ANTIALIASED_QUALITY, GGO_GRAY4_BITMAP).
//!
//! The TrueType rules, as measured on Windows:
//!
//! - A pixel is on when its centre is inside the outline or on it.
//! - Where the font's programs asked for dropout control (SCANCTRL,
//!   SCANTYPE; `tthint::Outline::dropout`), a piece of the glyph that
//!   passes between two neighbouring pixel centres without covering
//!   either still turns one of them on: the left (or lower) one (rules 0
//!   and 1), or the one nearer its middle (the "smart" rules 4 and 5;
//!   the left or lower one of two as near). The rows are swept first,
//!   then the columns (for thin horizontal pieces).
//! - Rules 1 and 5 leave out stubs: the piece must go on both ways, that
//!   is, the outline crosses the other three sides of the square between
//!   those two centres and the two of the next row (or column) twice,
//!   above and below. (The top of an H's stem between two columns is a
//!   stub and stays empty.) A glyph thinner than a pixel, with no centre
//!   inside its extent, keeps its stubs.
//! - A font without programs gets rule 0.
//! - The bitmap's box is the pixels whose centres are within the
//!   outline's extent (the first one right of its start where there is
//!   none): GetGlyphOutline's gmBlackBox and gmptGlyphOrigin. A contour
//!   of one point (an anchor) is not part of the glyph.
//! - With standard smoothing the same conversion runs on the outline
//!   four times as large; a pixel's level is how many of its 16 parts
//!   are on, and the box is the pixels those parts are in.
//!
//! Checked against Windows for the fonts OTW ships:
//! `ttfont/testdata/fontink-windows.txt` (scripts/windows-oracle/fontink.c).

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

type Point = (f64, f64);

/// A quadratic curve as lines no further than 1/512 pixel from it.
fn curve(out: &mut Vec<Point>, from: Point, control: Point, to: Point) {
    let bend = ((from.0 - 2.0 * control.0 + to.0).abs()).max((from.1 - 2.0 * control.1 + to.1).abs());
    let steps = ((bend * 128.0).sqrt().ceil() as usize).clamp(1, 128);
    for i in 1..steps {
        let t = i as f64 / steps as f64;
        let s = 1.0 - t;
        out.push((s * s * from.0 + 2.0 * s * t * control.0 + t * t * to.0, s * s * from.1 + 2.0 * s * t * control.1 + t * t * to.1));
    }
    out.push(to);
}

/// A TrueType contour (26.6 pixels; on and off curve points) as a closed
/// polygon in pixels: its last point joins its first.
fn flatten(contour: &[(i32, i32, bool)]) -> Vec<Point> {
    let n = contour.len();
    if n < 2 {
        return Vec::new();
    }
    let at = |i: usize| {
        let p = contour[i % n];
        ((p.0 as f64 / 64.0, p.1 as f64 / 64.0), p.2)
    };
    // From a point on the curve; of a contour without one, from between
    // its first and last.
    let (start, begin, count) = match (0..n).find(|&i| contour[i].2) {
        Some(i) => (at(i).0, i + 1, n - 1),
        None => {
            let (a, b) = (at(0).0, at(n - 1).0);
            (((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0), 0, n)
        }
    };
    let mut out = vec![start];
    let mut pen = start;
    let mut control: Option<Point> = None;
    for k in 0..count {
        let (point, on) = at(begin + k);
        if on {
            match control.take() {
                Some(c) => curve(&mut out, pen, c, point),
                None => out.push(point),
            }
            pen = point;
        } else {
            if let Some(c) = control {
                let middle = ((c.0 + point.0) / 2.0, (c.1 + point.1) / 2.0);
                curve(&mut out, pen, c, middle);
                pen = middle;
            }
            control = Some(point);
        }
    }
    if let Some(c) = control {
        curve(&mut out, pen, c, start);
        out.pop();
    }
    out
}

/// A piece of a contour that goes one way along the sweep (up or down):
/// what crosses each scan line once.
struct Run {
    up: bool,
    low: f64,
    high: f64,
    /// Its lines in the contour's order.
    lines: Vec<(Point, Point)>,
}

impl Run {
    /// Where the run crosses the scan line at `y`. Of two lines that meet
    /// there the later is taken: past a flat piece between them.
    fn cross(&self, y: f64) -> Option<f64> {
        if y < self.low || y > self.high {
            return None;
        }
        let (a, b) = self.lines.iter().rev().find(|(a, b)| a.1.min(b.1) <= y && y <= a.1.max(b.1))?;
        Some(if a.1 == y {
            a.0
        } else if b.1 == y {
            b.0
        } else {
            a.0 + (y - a.1) * (b.0 - a.0) / (b.1 - a.1)
        })
    }
}

/// The runs of closed polygons, swept along y.
fn runs(polygons: &[Vec<Point>]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for polygon in polygons {
        let n = polygon.len();
        // The lines that are not flat.
        let lines: Vec<(Point, Point)> = (0..n).map(|i| (polygon[i], polygon[(i + 1) % n])).filter(|(a, b)| a.1 != b.1).collect();
        let up = |line: &(Point, Point)| line.1 .1 > line.0 .1;
        // From a line that turns.
        let Some(first) = (0..lines.len()).find(|&i| up(&lines[i]) != up(&lines[(i + lines.len() - 1) % lines.len()])) else { continue };
        for k in 0..lines.len() {
            let line = lines[(first + k) % lines.len()];
            let (low, high) = (line.0 .1.min(line.1 .1), line.0 .1.max(line.1 .1));
            // (A contour's first line starts a run of its own.)
            match out.last_mut().filter(|run| k != 0 && run.up == up(&line)) {
                Some(run) => {
                    run.low = run.low.min(low);
                    run.high = run.high.max(high);
                    run.lines.push(line);
                }
                None => out.push(Run { up: up(&line), low, high, lines: vec![line] }),
            }
        }
    }
    out
}

/// A stretch of a scan line inside the outline: from `from` to `to`.
struct Span {
    from: f64,
    to: f64,
}

/// The stretches of the scan line at `y`: the runs going up and the
/// runs going down that cross it, each kind in order, taken in pairs.
fn spans(runs: &[Run], y: f64) -> Vec<Span> {
    let (mut ups, mut downs) = (Vec::new(), Vec::new());
    for run in runs {
        if let Some(x) = run.cross(y) {
            if run.up { &mut ups } else { &mut downs }.push(x);
        }
    }
    let by_place = |a: &f64, b: &f64| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal);
    ups.sort_by(by_place);
    downs.sort_by(by_place);
    ups.iter().zip(&downs).map(|(l, r)| Span { from: l.min(*r), to: l.max(*r) }).collect()
}

/// How often the outline crosses the scan line at `at` between `from`
/// and `to`.
fn crossings(runs: &[Run], at: f64, from: f64, to: f64) -> usize {
    runs.iter().filter_map(|run| run.cross(at)).filter(|x| (from..=to).contains(x)).count()
}

/// The pixels (by their index along the scan line) whose centres a
/// stretch covers: first and last; none when the first is past the last.
fn covered(span: &Span) -> (i64, i64) {
    ((span.from - 0.5).ceil() as i64, (span.to - 0.5).floor() as i64)
}

/// The pixel a stretch that covers no centre turns on under the dropout
/// rule `mode`, of the two it lies between (returned after it: the upper
/// and the lower); none for a stub the rule leaves out, or a stretch
/// that is not between neighbours. `runs` are those of this sweep,
/// `across` those of the other; `thin`: no centre is inside the glyph's
/// extent this way.
fn dropout(mode: u8, span: &Span, runs: &[Run], across: &[Run], y: f64, thin: bool) -> Option<(i64, i64, i64)> {
    let (first, last) = covered(span);
    if first != last + 1 {
        return None;
    }
    if mode & 1 != 0 && !thin {
        // The square to the next scan line, each way: its far side and
        // its two sides along the sweep.
        let (a, b) = (last as f64 + 0.5, first as f64 + 0.5);
        let goes_on = |far: f64, low: f64| crossings(runs, far, a, b) + crossings(across, a, low, low + 1.0) + crossings(across, b, low, low + 1.0) >= 2;
        if !goes_on(y + 1.0, y) || !goes_on(y - 1.0, y - 1.0) {
            return None;
        }
    }
    let pixel = if mode & 4 != 0 { ((span.from + span.to) / 2.0 - 1.0).ceil() as i64 } else { last };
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

/// The pixels of an outline (contours of 26.6 pixel points, y up, from
/// the glyph's origin), with the dropout rule its font asked for. None
/// for no outline.
pub fn scan(contours: &[Vec<(i32, i32, bool)>], rule: Option<u8>) -> Option<Bitmap> {
    let points = || contours.iter().filter(|c| c.len() > 1).flatten();
    let (min_x, max_x) = (points().map(|p| p.0).min()?, points().map(|p| p.0).max()?);
    let (min_y, max_y) = (points().map(|p| p.1).min()?, points().map(|p| p.1).max()?);
    let ((left, right, thin_x), (bottom, top, thin_y)) = (extent(min_x, max_x), extent(min_y, max_y));
    let (width, height) = ((right - left) as usize, (top - bottom) as usize);
    if width > 8192 || height > 8192 {
        return None;
    }
    let mut bitmap = Bitmap { left, top, width, height, bits: vec![false; width * height] };
    let polygons: Vec<Vec<Point>> = contours.iter().filter(|c| c.len() > 1).map(|c| flatten(c)).collect();
    let rows = runs(&polygons);
    let turned: Vec<Vec<Point>> = polygons.iter().map(|p| p.iter().map(|&(x, y)| (y, x)).collect()).collect();
    let columns = runs(&turned);
    let index = |column: i64, row: i64| (column >= left as i64 && column < right as i64 && row >= bottom as i64 && row < top as i64).then(|| (top as i64 - 1 - row) as usize * width + (column - left as i64) as usize);
    for row in bottom as i64..top as i64 {
        let y = row as f64 + 0.5;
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
            let Some((mut pixel, first, last)) = dropout(mode, span, &rows, &columns, y, thin_x) else { continue };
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
    // The columns, for what passes between two rows' centres.
    if let Some(mode) = rule {
        for column in left as i64..right as i64 {
            let x = column as f64 + 0.5;
            for span in &spans(&columns, x) {
                let Some((mut pixel, first, last)) = dropout(mode, span, &columns, &rows, x, thin_y) else { continue };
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
