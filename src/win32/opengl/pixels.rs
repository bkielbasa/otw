//! The raster position and what draws at it: glRasterPos and
//! glWindowPos, glDrawPixels, and glBitmap (which wglUseFontBitmaps'
//! display lists of glyphs call).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::*;
use crate::win32::raster;

/// A glBitmap: its size, the origin and advance, and its bits (rows
/// bottom first, `(width + 7) / 8` bytes each, the most significant bit
/// leftmost).
#[derive(Clone, Debug, PartialEq)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub origin: (f32, f32),
    pub advance: (f32, f32),
    pub bits: Vec<u8>,
}

impl Bitmap {
    pub fn bit(&self, x: u32, y: u32) -> bool {
        let stride = self.width.div_ceil(8);
        self.bits.get((y * stride + x / 8) as usize).is_some_and(|b| b & (0x80 >> (x % 8)) != 0)
    }
}

impl Context {
    /// glRasterPos: an object position through the matrices; outside the
    /// clip volume the raster position is invalid.
    pub fn set_raster_pos(&mut self, position: [f32; 4]) {
        let mut v = self.current;
        v.position = position;
        let clip = self.transform_vertex_public(&v).position;
        let w = clip[3];
        if w <= 0.0 || (0..3).any(|i| clip[i].abs() > w) {
            self.raster_pos = None;
            return;
        }
        let [vx, vy, vw, vh] = self.viewport;
        let x = vx as f32 + (clip[0] / w + 1.0) * 0.5 * vw as f32;
        let y = vy as f32 + (clip[1] / w + 1.0) * 0.5 * vh as f32;
        let (n, f) = self.depth_range;
        let z = n + (clip[2] / w + 1.0) * 0.5 * (f - n);
        self.raster_pos = Some(([x, y, z], self.current.color));
    }

    /// glWindowPos: window coordinates as they are.
    pub fn set_window_pos(&mut self, position: [f32; 3]) {
        self.raster_pos = Some((position, self.current.color));
    }

    fn put(&mut self, x: i32, y: i32, color: [f32; 4]) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        if self.is_enabled(GL_SCISSOR_TEST) {
            let [sx, sy, sw, sh] = self.scissor;
            if x < sx || y < sy || x >= sx + sw || y >= sy + sh {
                return;
            }
        }
        let row = self.height as i32 - 1 - y;
        self.color[(row as u32 * self.width + x as u32) as usize] = raster::pack_argb(color);
    }

    /// glDrawPixels: `texels` (0xAARRGGBB, bottom row first) with their
    /// lower left at the raster position.
    pub fn draw_pixels(&mut self, width: u32, height: u32, texels: &[u32]) {
        let Some(([x, y, _], _)) = self.raster_pos else { return };
        let (x0, y0) = (x.floor() as i32, y.floor() as i32);
        for row in 0..height {
            for column in 0..width {
                if let Some(&t) = texels.get((row * width + column) as usize) {
                    self.put(x0 + column as i32, y0 + row as i32, raster::unpack_argb(t));
                }
            }
        }
    }

    /// glBitmap: the raster colour where bits are set, then the raster
    /// position moves by the advance.
    pub fn bitmap(&mut self, b: &Bitmap) {
        let Some(([x, y, z], color)) = self.raster_pos else { return };
        let x0 = (x - b.origin.0).floor() as i32;
        let y0 = (y - b.origin.1).floor() as i32;
        for row in 0..b.height {
            for column in 0..b.width {
                if b.bit(column, row) {
                    self.put(x0 + column as i32, y0 + row as i32, color);
                }
            }
        }
        self.raster_pos = Some(([x + b.advance.0, y + b.advance.1, z], color));
    }
}
