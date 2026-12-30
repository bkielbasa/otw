//! A primitive's fragments gathered by 2x2 quad, a pair of rows at a time
//! (#293, #323) or across rows (#346): the rasterizer hands out pixels row
//! by row, and a pixel shader that runs a quad at a time
//! (`dxbc::execute_quad`) wants the four pixels of each quad together.
//! Direct3D's pixel stage and OpenGL's fragment stage both feed their quads
//! from here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{Fragment, Rect};

/// A fragment waiting for its quad: all of it but its values.
#[derive(Clone, Copy, Debug)]
pub struct Waiting {
    /// Its place in the gathered fragments (`Quads::values`).
    pub index: u32,
    pub x: i32,
    pub y: i32,
    pub z: f32,
    pub inv_w: f32,
    pub front: bool,
    pub mask: u32,
    pub dz: [f32; 2],
}

/// The most fragments a gatherer that spans rows (`Quads::set_spanning`)
/// keeps waiting, and the most quad slots its grid of rows and columns
/// takes: past either, the quads waiting are shaded first.
pub const SPAN_FRAGMENTS: usize = 1 << 15;
pub const SPAN_SLOTS: usize = 1 << 20;

/// The fragments of a primitive by 2x2 quad: in a pair of rows, or, for a
/// gatherer that spans rows (#346), in any rows.
pub struct Quads {
    /// The first fragment's pair of rows (y / 2): every fragment's, unless
    /// the gatherer spans rows.
    pub pair: i32,
    /// Whether fragments of other pairs of rows join (`set_spanning`).
    spanning: bool,
    /// The first quad column and pair of rows `slots` has, and how many.
    base: i32,
    columns: usize,
    pair_base: i32,
    pairs: usize,
    /// By pair of rows less `pair_base`, then quad column less `base`: the
    /// quad's place in `quads`, or u32::MAX.
    slots: Vec<u32>,
    /// Each quad's column and its fragment per lane (u32::MAX: none), in
    /// the order they came. Lane `l` is (2 column + (l & 1), 2 pair +
    /// (l >> 1)), its pair `pair_of`.
    pub quads: Vec<(i32, [u32; 4])>,
    rows: Vec<i32>,
    fragments: Vec<Waiting>,
    values: Vec<f32>,
    stride: usize,
    /// How long the shading has had its processor (`clear` steps aside).
    spell: std::parallel::Spell,
}

impl Quads {
    /// For fragments within `clip` (others are taken too, less cheaply),
    /// a pair of rows at a time.
    pub fn new(clip: Rect) -> Quads {
        let mut quads = Quads {
            pair: 0,
            spanning: false,
            base: 0,
            columns: 0,
            pair_base: 0,
            pairs: 1,
            slots: Vec::new(),
            quads: Vec::new(),
            rows: Vec::new(),
            fragments: Vec::new(),
            values: Vec::new(),
            stride: 0,
            spell: std::parallel::Spell::begin(),
        };
        quads.reset(clip);
        quads
    }

    /// As `new(clip)` makes it, in the lists it has (a pixel stage's band
    /// reuses one, #394).
    pub fn reset(&mut self, clip: Rect) {
        self.base = clip.x0.div_euclid(2);
        self.columns = ((clip.x1 - clip.x0).max(0) / 2 + 2) as usize;
        (self.pair, self.spanning, self.pair_base, self.pairs, self.stride) = (0, false, 0, 1, 0);
        self.slots.clear();
        self.slots.resize(self.columns, u32::MAX);
        self.quads.clear();
        self.rows.clear();
        self.fragments.clear();
        self.values.clear();
    }

    /// Whether fragments of different pairs of rows wait together (#346:
    /// a wide line's copies, which the rasterizer draws one after another,
    /// each crossing many pairs of rows). Only while nothing waits.
    pub fn set_spanning(&mut self, spanning: bool) {
        debug_assert!(self.quads.is_empty());
        self.spanning = spanning;
    }

    /// Quad `k`'s pair of rows.
    pub fn pair_of(&self, k: usize) -> i32 {
        self.rows[k]
    }

    /// Whether `f` can join the waiting quads: the same number of values,
    /// the same pair of rows (unless spanning, within its limits), its
    /// lane still free.
    pub fn takes(&self, f: &Fragment) -> bool {
        if self.quads.is_empty() {
            return true;
        }
        if f.values.len() != self.stride {
            return false;
        }
        let pair = f.y.div_euclid(2);
        if !self.spanning {
            if pair != self.pair {
                return false;
            }
        } else {
            if self.fragments.len() >= SPAN_FRAGMENTS {
                return false;
            }
            let lo = pair.min(self.pair_base);
            let hi = pair.max(self.pair_base + self.pairs as i32 - 1);
            if (hi - lo + 1) as usize * self.columns > SPAN_SLOTS {
                return false;
            }
        }
        match self.slot(f.x.div_euclid(2), pair) {
            Some(q) if q != u32::MAX => self.quads[q as usize].1[lane(f)] == u32::MAX,
            _ => true,
        }
    }

    /// The quad at column `qx` of pair `pair` (u32::MAX: none yet), if
    /// `slots` has its place.
    fn slot(&self, qx: i32, pair: i32) -> Option<u32> {
        let (column, row) = (qx - self.base, pair - self.pair_base);
        if column < 0 || row < 0 || column as usize >= self.columns || row as usize >= self.pairs {
            return None;
        }
        Some(self.slots[row as usize * self.columns + column as usize])
    }

    /// Make `slots` cover columns `c0..=c1` and pairs `p0..=p1` as well as
    /// what it covered, each waiting quad in its new place.
    fn regrid(&mut self, c0: i32, c1: i32, p0: i32, p1: i32) {
        let (c0, c1) = (c0.min(self.base), c1.max(self.base + self.columns as i32 - 1));
        let (p0, p1) = (p0.min(self.pair_base), p1.max(self.pair_base + self.pairs as i32 - 1));
        let (columns, pairs) = ((c1 - c0 + 1) as usize, (p1 - p0 + 1) as usize);
        self.slots.clear();
        self.slots.resize(columns * pairs, u32::MAX);
        (self.base, self.columns, self.pair_base, self.pairs) = (c0, columns, p0, pairs);
        for (k, (&(qx, _), &pair)) in self.quads.iter().zip(&self.rows).enumerate() {
            self.slots[(pair - p0) as usize * columns + (qx - c0) as usize] = k as u32;
        }
    }

    /// Add `f` (one `takes`).
    pub fn push(&mut self, f: &Fragment) {
        let (qx, pair) = (f.x.div_euclid(2), f.y.div_euclid(2));
        if self.quads.is_empty() {
            self.pair = pair;
            self.stride = f.values.len();
            // Nothing waits: the grid's rows start at this pair.
            self.pair_base = pair;
        }
        let column = qx - self.base;
        if column < 0 || column as usize >= self.columns {
            // Outside the clip rectangle: never rasterized; grow anyway.
            self.regrid(qx, qx, pair, pair);
        }
        let row = pair - self.pair_base;
        if row < 0 || row as usize >= self.pairs {
            // A pair of rows the grid lacks (spanning): grow it by as many
            // pairs as it has, within its limit, so that a line crossing
            // many pairs regrids a few times only.
            let span = (pair.max(self.pair_base + self.pairs as i32 - 1) - pair.min(self.pair_base) + 1) as usize;
            let more = self.pairs.min((SPAN_SLOTS / self.columns).saturating_sub(span)) as i32;
            let (p0, p1) = if row < 0 { (pair - more, pair) } else { (pair, pair + more) };
            self.regrid(qx, qx, p0, p1);
        }
        let at = (pair - self.pair_base) as usize * self.columns + (qx - self.base) as usize;
        if self.slots[at] == u32::MAX {
            self.slots[at] = self.quads.len() as u32;
            self.quads.push((qx, [u32::MAX; 4]));
            self.rows.push(pair);
        }
        let index = self.fragments.len() as u32;
        self.quads[self.slots[at] as usize].1[lane(f)] = index;
        self.fragments.push(Waiting { index, x: f.x, y: f.y, z: f.z, inv_w: f.inv_w, front: f.front, mask: f.mask, dz: f.dz });
        self.values.extend_from_slice(f.values);
    }

    pub fn fragment(&self, index: u32) -> Waiting {
        self.fragments[index as usize]
    }

    pub fn values(&self, index: u32) -> &[f32] {
        let at = index as usize * self.stride;
        &self.values[at..at + self.stride]
    }

    /// Fragment `index` as the rasterizer gave it.
    pub fn whole(&self, index: u32) -> Fragment<'_> {
        let w = self.fragment(index);
        Fragment { x: w.x, y: w.y, z: w.z, inv_w: w.inv_w, front: w.front, values: self.values(index), mask: w.mask, dz: w.dz }
    }

    pub fn clear(&mut self) {
        for (&(qx, _), &pair) in self.quads.iter().zip(&self.rows) {
            self.slots[(pair - self.pair_base) as usize * self.columns + (qx - self.base) as usize] = u32::MAX;
        }
        self.quads.clear();
        self.rows.clear();
        self.fragments.clear();
        self.values.clear();
        // The quads that waited were shaded: a pair of rows' work, or a
        // spanning gatherer's fill. Kernel code keeps its processor until
        // it gives way, and a band of a dear shader is many milliseconds
        // (#2929): the other ready tasks are let in once a millisecond.
        self.spell.step();
    }
}

/// `f`'s lane in its quad.
fn lane(f: &Fragment) -> usize {
    (f.x & 1) as usize + 2 * (f.y & 1) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: i32, y: i32, values: &[f32]) -> Fragment<'_> {
        Fragment { x, y, z: 0.5, inv_w: 1.0, front: true, values, mask: 1, dz: [0.0; 2] }
    }

    fn clip() -> Rect {
        Rect { x0: 0, y0: 0, x1: 64, y1: 64 }
    }

    #[test]
    fn a_pair_of_rows_at_a_time_unless_spanning() {
        let v = [1.0];
        let mut q = Quads::new(clip());
        q.push(&at(3, 4, &v));
        assert!(q.takes(&at(2, 5, &v)));
        assert!(!q.takes(&at(3, 6, &v)), "another pair of rows waits for the next batch");
        q.clear();
        q.set_spanning(true);
        q.push(&at(3, 4, &v));
        assert!(q.takes(&at(3, 6, &v)) && q.takes(&at(3, 2, &v)));
    }

    #[test]
    fn spanning_gathers_a_sloped_wide_lines_copies_into_whole_quads() {
        // #346: two copies of a sloped line, one row apart, drawn one
        // after the other, the first crossing six pairs of rows (up, then
        // down the grid's rows so that it grows both ways).
        let v = [0.0, 1.0];
        for down in [false, true] {
            let mut q = Quads::new(clip());
            q.set_spanning(true);
            let y = |x: i32| if down { 40 - 2 * (x / 8) } else { 2 * (x / 8) + 4 };
            for copy in 0..2 {
                for x in 0..48 {
                    let f = at(x, y(x) + copy, &v);
                    assert!(q.takes(&f), "({}, {})", f.x, f.y);
                    q.push(&f);
                }
            }
            assert_eq!(q.quads.len(), 24);
            for (k, &(qx, lanes)) in q.quads.iter().enumerate() {
                assert!(lanes.iter().all(|&i| i != u32::MAX), "quad {k} is whole");
                for (l, &i) in lanes.iter().enumerate() {
                    let f = q.fragment(i);
                    assert_eq!((f.x, f.y), (2 * qx + (l as i32 & 1), 2 * q.pair_of(k) + (l as i32 >> 1)));
                    assert_eq!(q.values(i), &v);
                }
            }
            q.clear();
            assert!(q.quads.is_empty() && q.slots.iter().all(|&s| s == u32::MAX));
        }
    }

    #[test]
    fn a_taken_lane_or_another_stride_waits_for_the_next_batch() {
        let (v, w) = ([1.0], [1.0, 2.0]);
        let mut q = Quads::new(clip());
        q.set_spanning(true);
        q.push(&at(5, 9, &v));
        q.push(&at(5, 31, &v));
        assert!(!q.takes(&at(5, 9, &v)), "the pixel's lane is taken");
        assert!(!q.takes(&at(5, 31, &v)));
        assert!(q.takes(&at(4, 31, &v)));
        assert!(!q.takes(&at(4, 31, &w)), "a different number of values");
    }

    #[test]
    fn spanning_stops_at_its_limits() {
        let v = [1.0];
        let mut q = Quads::new(clip());
        q.set_spanning(true);
        // Columns: 64 / 2 + 2; the grid takes SPAN_SLOTS / 34 pairs.
        let pairs = (SPAN_SLOTS / 34) as i32;
        q.push(&at(0, 0, &v));
        assert!(q.takes(&at(0, 2 * (pairs - 1), &v)));
        assert!(!q.takes(&at(0, 2 * pairs, &v)), "past the grid's limit");
        q.push(&at(0, 2 * (pairs - 1), &v));
        assert!(q.slots.len() <= SPAN_SLOTS);
        assert!(q.takes(&at(1, 2 * (pairs - 1), &v)));
        q.clear();
        q.push(&at(0, 0, &v));
        for n in 1..SPAN_FRAGMENTS {
            let f = at(n as i32 % 64, 2 * (n as i32 / 64), &v);
            assert!(q.takes(&f), "fragment {n}");
            q.push(&f);
        }
        assert!(!q.takes(&at(1, 1, &v)), "past the fragments' limit");
    }

    #[test]
    fn fragments_outside_the_clip_rectangle_grow_the_grid() {
        let v = [1.0];
        for spanning in [false, true] {
            let mut q = Quads::new(clip());
            q.set_spanning(spanning);
            q.push(&at(10, 10, &v));
            for x in [-7, 100, 11] {
                let f = at(x, 11, &v);
                assert!(q.takes(&f));
                q.push(&f);
            }
            assert_eq!(q.quads.iter().map(|&(qx, _)| qx).collect::<Vec<_>>(), [5, -4, 50]);
            assert!(!q.takes(&at(-7, 11, &v)) && !q.takes(&at(100, 11, &v)) && !q.takes(&at(11, 11, &v)));
            q.clear();
            assert!(q.slots.iter().all(|&s| s == u32::MAX));
        }
    }
}
