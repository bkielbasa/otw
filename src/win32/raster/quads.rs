//! A primitive's fragments gathered by 2x2 quad, a pair of rows at a time
//! (#293, #323): the rasterizer hands out pixels row by row, and a pixel
//! shader that runs a quad at a time (`dxbc::execute_quad`) wants the four
//! pixels of each quad together. Direct3D's pixel stage and OpenGL's
//! fragment stage both feed their quads from here.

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

/// The fragments of a primitive in a pair of rows, by 2x2 quad.
pub struct Quads {
    /// The pair of rows (y / 2).
    pub pair: i32,
    /// The first quad column `slots` has.
    base: i32,
    /// By quad column less `base`: the quad's place in `quads`, or
    /// u32::MAX.
    slots: Vec<u32>,
    /// Each quad's column and its fragment per lane (u32::MAX: none), in
    /// the order they came. Lane `l` is (2 column + (l & 1), 2 pair +
    /// (l >> 1)).
    pub quads: Vec<(i32, [u32; 4])>,
    fragments: Vec<Waiting>,
    values: Vec<f32>,
    stride: usize,
}

impl Quads {
    /// For fragments within `clip` (others are taken too, less cheaply).
    pub fn new(clip: Rect) -> Quads {
        let base = clip.x0.div_euclid(2);
        let columns = ((clip.x1 - clip.x0).max(0) / 2 + 2) as usize;
        Quads { pair: 0, base, slots: vec![u32::MAX; columns], quads: Vec::new(), fragments: Vec::new(), values: Vec::new(), stride: 0 }
    }

    /// Whether `f` can join the waiting quads: the same pair of rows and
    /// the same number of values, its lane still free.
    pub fn takes(&self, f: &Fragment) -> bool {
        if self.quads.is_empty() {
            return true;
        }
        if f.y.div_euclid(2) != self.pair || f.values.len() != self.stride {
            return false;
        }
        let column = f.x.div_euclid(2) - self.base;
        let lane = (f.x & 1) as usize + 2 * (f.y & 1) as usize;
        match self.slots.get(column as usize).filter(|_| column >= 0) {
            Some(&q) if q != u32::MAX => self.quads[q as usize].1[lane] == u32::MAX,
            _ => true,
        }
    }

    /// Add `f` (one `takes`).
    pub fn push(&mut self, f: &Fragment) {
        if self.quads.is_empty() {
            self.pair = f.y.div_euclid(2);
            self.stride = f.values.len();
        }
        let qx = f.x.div_euclid(2);
        let column = qx - self.base;
        if column < 0 {
            // Left of the clip rectangle: never rasterized; grow anyway.
            let grow = (-column) as usize;
            let (mut slots, base) = (vec![u32::MAX; grow], self.base + column);
            slots.extend_from_slice(&self.slots);
            self.slots = slots;
            self.base = base;
        }
        let column = (qx - self.base) as usize;
        if column >= self.slots.len() {
            self.slots.resize(column + 1, u32::MAX);
        }
        if self.slots[column] == u32::MAX {
            self.slots[column] = self.quads.len() as u32;
            self.quads.push((qx, [u32::MAX; 4]));
        }
        let lane = (f.x & 1) as usize + 2 * (f.y & 1) as usize;
        let index = self.fragments.len() as u32;
        self.quads[self.slots[column] as usize].1[lane] = index;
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
        for &(qx, _) in &self.quads {
            if let Some(slot) = self.slots.get_mut((qx - self.base) as usize) {
                *slot = u32::MAX;
            }
        }
        self.quads.clear();
        self.fragments.clear();
        self.values.clear();
    }
}
