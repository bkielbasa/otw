//! GdipWindingModeOutline (GraphicsPath::Outline): a path made the
//! border of the area its figures cover together (#2954). SumatraPDF
//! calls it on the rectangles of a text selection and of a search hit
//! before it draws their border; with no handler, finding a word or
//! selecting text ended the program.
//!
//! As measured on Windows (`scripts/windows-oracle/outline2954.cpp`, run
//! 52655473884, Server 2025 and 2022 alike; `testdata/outline2954-windows.txt`):
//!
//! - The figures are flattened through the matrix, every one closed, and
//!   the result's fill mode is alternate whatever the path's was; a path
//!   of the alternate mode is outlined as one of the winding mode. An
//!   empty path stays as it is.
//! - Figures that overlap become one figure around both; a figure inside
//!   another the same way round goes; one the other way round (a hole)
//!   stays, the way it went; the same figure twice is one.
//! - Figures that only touch along an edge stay apart, the shared edge
//!   in both, and a figure gets a point where another's corner lies on
//!   its edge.
//! - A figure of the result starts where the first of its lines in the
//!   path's order starts and goes the way that line went; points on a
//!   straight line stay.
//!
//! How: every line is cut where another meets it; a piece stays when
//! exactly one of its two sides is covered (the winding number of the
//! figures there, not counting a figure that has the same piece the
//! other way: that one only touches); the pieces left are chained.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::geom::{Matrix, Path, Pt};

/// A point in the precision the cuts are made in.
type P = (f64, f64);

/// More lines than this are not outlined (the work grows with their
/// square): the figures stay, flattened, to be filled by winding.
const MOST_LINES: usize = 4000;
/// How far from a piece its two sides are looked at.
const SIDE: f64 = 1e-4;
/// Points nearer than this are one.
const SAME: f64 = 1e-6;

/// One line of a figure.
#[derive(Clone, Copy)]
struct Line {
    a: P,
    b: P,
    figure: usize,
}

/// A grid the points are told apart on, for chaining.
fn key(p: P) -> (i64, i64) {
    ((p.0 * 4096.0).round() as i64, (p.1 * 4096.0).round() as i64)
}

/// How often figure `lines` winds round `p`.
fn winding(lines: &[Line], p: P) -> i32 {
    let mut count = 0;
    for l in lines {
        if (l.a.1 <= p.1) != (l.b.1 <= p.1) {
            let x = l.a.0 + (p.1 - l.a.1) / (l.b.1 - l.a.1) * (l.b.0 - l.a.0);
            if x > p.0 {
                count += if l.b.1 > l.a.1 { 1 } else { -1 };
            }
        }
    }
    count
}

/// Where along `l` (0 to 1) the line `o` cuts or meets it.
fn cuts(l: &Line, o: &Line, out: &mut Vec<f64>) {
    let (dx, dy) = (l.b.0 - l.a.0, l.b.1 - l.a.1);
    let length2 = dx * dx + dy * dy;
    if length2 < SAME * SAME {
        return;
    }
    let (ex, ey) = (o.b.0 - o.a.0, o.b.1 - o.a.1);
    let cross = dx * ey - dy * ex;
    let scale = length2.sqrt() * (ex * ex + ey * ey).sqrt();
    if cross.abs() > 1e-12 * scale.max(1.0) {
        // They cross at one point, if within both.
        let (wx, wy) = (o.a.0 - l.a.0, o.a.1 - l.a.1);
        let t = (wx * ey - wy * ex) / cross;
        let u = (wx * dy - wy * dx) / cross;
        if (-1e-9..=1.0 + 1e-9).contains(&u) && t > 1e-9 && t < 1.0 - 1e-9 {
            out.push(t);
        }
        return;
    }
    // Parallel: the other's ends, where they lie on this line.
    for q in [o.a, o.b] {
        let (wx, wy) = (q.0 - l.a.0, q.1 - l.a.1);
        let off = (wx * dy - wy * dx).abs() / length2.sqrt();
        let t = (wx * dx + wy * dy) / length2;
        if off < SAME && t > 1e-9 && t < 1.0 - 1e-9 {
            out.push(t);
        }
    }
}

/// The figures (closed polygons) as the figures around what they cover.
pub fn outline(figures: &[Vec<Pt>]) -> Vec<Vec<Pt>> {
    let mut lines: Vec<Line> = Vec::new();
    for (figure, points) in figures.iter().enumerate() {
        for i in 0..points.len() {
            let (a, b) = (points[i], points[(i + 1) % points.len()]);
            lines.push(Line { a: (a.0.into(), a.1.into()), b: (b.0.into(), b.1.into()), figure });
        }
    }
    if lines.len() > MOST_LINES {
        return figures.to_vec();
    }
    // Each figure's own lines, for its winding number.
    let mut of_figure: Vec<Vec<Line>> = vec![Vec::new(); figures.len()];
    for l in &lines {
        of_figure[l.figure].push(*l);
    }
    // The pieces: every line cut where another meets it.
    let mut pieces: Vec<Line> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        let mut at = vec![0.0, 1.0];
        for (j, o) in lines.iter().enumerate() {
            if i != j {
                cuts(l, o, &mut at);
            }
        }
        at.sort_by(|x, y| x.partial_cmp(y).unwrap_or(core::cmp::Ordering::Equal));
        let point = |t: f64| (l.a.0 + t * (l.b.0 - l.a.0), l.a.1 + t * (l.b.1 - l.a.1));
        for pair in at.windows(2) {
            let (a, b) = (if pair[0] == 0.0 { l.a } else { point(pair[0]) }, if pair[1] == 1.0 { l.b } else { point(pair[1]) });
            if key(a) != key(b) {
                pieces.push(Line { a, b, figure: l.figure });
            }
        }
    }
    // Those with one side covered and the other not.
    let mut kept: Vec<Line> = Vec::new();
    for (i, p) in pieces.iter().enumerate() {
        let (ka, kb) = (key(p.a), key(p.b));
        // The same piece of an earlier line the same way: once.
        if pieces[..i].iter().any(|q| key(q.a) == ka && key(q.b) == kb) {
            continue;
        }
        // Figures with this piece the other way only touch here.
        let touching: Vec<usize> = pieces.iter().filter(|q| q.figure != p.figure && key(q.a) == kb && key(q.b) == ka).map(|q| q.figure).collect();
        let (dx, dy) = (p.b.0 - p.a.0, p.b.1 - p.a.1);
        let length = (dx * dx + dy * dy).sqrt();
        let (nx, ny) = (-dy / length * SIDE, dx / length * SIDE);
        let middle = ((p.a.0 + p.b.0) / 2.0, (p.a.1 + p.b.1) / 2.0);
        let covered = |side: f64| {
            let at = (middle.0 + side * nx, middle.1 + side * ny);
            (0..figures.len()).filter(|f| !touching.contains(f)).map(|f| winding(&of_figure[f], at)).sum::<i32>() != 0
        };
        if covered(1.0) != covered(-1.0) {
            kept.push(*p);
        }
    }
    // Chained: each figure from its first piece, the way it went.
    let mut used = vec![false; kept.len()];
    let mut out = Vec::new();
    for first in 0..kept.len() {
        if used[first] {
            continue;
        }
        let start = key(kept[first].a);
        let mut points: Vec<Pt> = Vec::new();
        let mut current = first;
        loop {
            used[current] = true;
            let piece = kept[current];
            points.push((piece.a.0 as f32, piece.a.1 as f32));
            let end = key(piece.b);
            if end == start {
                break;
            }
            let next = |same_figure: bool| (0..kept.len()).find(|&i| !used[i] && key(kept[i].a) == end && (!same_figure || kept[i].figure == piece.figure));
            match next(true).or_else(|| next(false)) {
                Some(i) => current = i,
                None => {
                    points.push((piece.b.0 as f32, piece.b.1 as f32));
                    break;
                }
            }
        }
        if points.len() >= 3 {
            out.push(points);
        }
    }
    out
}

/// The path outlined (GdipWindingModeOutline): its figures through
/// `matrix`, curves made lines to within `tolerance`.
pub fn outlined(path: &Path, matrix: &Matrix, tolerance: f32) -> Path {
    if path.is_empty() {
        return path.clone();
    }
    let figures: Vec<Vec<Pt>> = path.flatten(matrix, tolerance).into_iter().map(|(points, _)| points).filter(|points| points.len() >= 3).collect();
    let many = figures.iter().map(Vec::len).sum::<usize>() > MOST_LINES;
    // (Not outlined: the same area when filled by winding.)
    let mut out = Path::new(many);
    for points in outline(&figures) {
        out.add_polygon(&points);
    }
    out
}

#[cfg(test)]
#[path = "outline_tests.rs"]
mod tests;
