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
        let colors: Vec<[f32; 4]> = texels.iter().map(|&t| self.transfer(raster::unpack_argb(t))).collect();
        self.put_zoomed(x, y, width, height, &colors);
    }

    /// glPixelTransfer's scale and bias of a colour.
    pub fn transfer(&self, c: [f32; 4]) -> [f32; 4] {
        core::array::from_fn(|i| (c[i] * self.pixel_scale[i] + self.pixel_bias[i]).clamp(0.0, 1.0))
    }

    /// Pixels (`width` x `height`, bottom row first) at window (x, y),
    /// each glPixelZoom's size: pixel (i, j) covers the window pixels
    /// whose centres fall in [x + zx·i, x + zx·(i + 1)) (and so in y).
    fn put_zoomed(&mut self, x: f32, y: f32, width: u32, height: u32, colors: &[[f32; 4]]) {
        let (zx, zy) = self.pixel_zoom;
        if (zx, zy) == (1.0, 1.0) {
            let (x0, y0) = (x.floor() as i32, y.floor() as i32);
            for row in 0..height {
                for column in 0..width {
                    if let Some(&c) = colors.get((row * width + column) as usize) {
                        self.put(x0 + column as i32, y0 + row as i32, c);
                    }
                }
            }
            return;
        }
        // The window pixels a span [a, b) covers (by their centres).
        let span = |a: f32, b: f32| {
            let (lo, hi) = (a.min(b), a.max(b));
            ((lo - 0.5).ceil() as i32)..((hi - 0.5).ceil() as i32)
        };
        for row in 0..height {
            let ys = span(y + zy * row as f32, y + zy * (row + 1) as f32);
            for column in 0..width {
                let Some(&c) = colors.get((row * width + column) as usize) else { continue };
                let xs = span(x + zx * column as f32, x + zx * (column + 1) as f32);
                for py in ys.clone() {
                    for px in xs.clone() {
                        self.put(px, py, c);
                    }
                }
            }
        }
    }

    /// glCopyPixels: the read framebuffer's rectangle at (x, y) drawn at
    /// the raster position (colour; depth and stencil copied as they are).
    pub fn copy_pixels(&mut self, x: i32, y: i32, width: u32, height: u32, kind: u32) {
        let Some(([rx, ry, _], _)) = self.raster_pos else { return };
        match kind {
            0x1801 | 0x1802 => {
                // GL_DEPTH, GL_STENCIL: within the framebuffer drawn into.
                let mut values = Vec::new();
                for row in 0..height as i32 {
                    for column in 0..width as i32 {
                        let (sx, sy) = (x + column, y + row);
                        let inside = sx >= 0 && sy >= 0 && sx < self.width as i32 && sy < self.height as i32;
                        let at = inside.then(|| ((self.height as i32 - 1 - sy) as u32 * self.width + sx as u32) as usize);
                        values.push(at);
                    }
                }
                let source: Vec<Option<(f32, u8)>> = values.iter().map(|a| a.map(|at| (self.depth.get(at).copied().unwrap_or(1.0), self.stencil.get(at).copied().unwrap_or(0)))).collect();
                let (x0, y0) = (rx.floor() as i32, ry.floor() as i32);
                for row in 0..height as i32 {
                    for column in 0..width as i32 {
                        let Some(Some((d, s))) = source.get((row * width as i32 + column) as usize).copied() else { continue };
                        let (px, py) = (x0 + column, y0 + row);
                        if px < 0 || py < 0 || px >= self.width as i32 || py >= self.height as i32 {
                            continue;
                        }
                        let at = ((self.height as i32 - 1 - py) as u32 * self.width + px as u32) as usize;
                        if kind == 0x1801 {
                            if let Some(slot) = self.depth.get_mut(at) {
                                *slot = d;
                            }
                        } else if let Some(slot) = self.stencil.get_mut(at) {
                            *slot = s;
                        }
                    }
                }
            }
            _ => {
                let mut colors = Vec::with_capacity((width * height) as usize);
                for row in 0..height as i32 {
                    for column in 0..width as i32 {
                        let c = self.read_framebuffer_pixel(x + column, y + row).unwrap_or([0.0; 4]);
                        colors.push(self.transfer(c));
                    }
                }
                self.put_zoomed(rx, ry, width, height, &colors);
            }
        }
    }

    /// glAccum: the accumulation buffer (the window's size) against the
    /// colour buffer, within the scissor.
    pub fn accum_op(&mut self, op: u32, value: f32) {
        let n = (self.width * self.height) as usize;
        if self.accum.len() != n {
            self.accum = vec![[0.0; 4]; n];
        }
        let rect = self.clip_rect();
        for y in rect.y0..rect.y1 {
            for x in rect.x0..rect.x1 {
                let at = (y as u32 * self.width + x as u32) as usize;
                let color = raster::unpack_argb(self.color[at]);
                let a = &mut self.accum[at];
                match op {
                    0x0100 => *a = core::array::from_fn(|i| a[i] + color[i] * value), // GL_ACCUM
                    0x0101 => *a = color.map(|c| c * value),                          // GL_LOAD
                    0x0103 => *a = a.map(|c| c * value),                              // GL_MULT
                    0x0104 => *a = a.map(|c| c + value),                              // GL_ADD
                    0x0102 => {
                        // GL_RETURN: through the colour write mask.
                        let out: [f32; 4] = core::array::from_fn(|i| if self.blend.write_mask & (1 << i) != 0 { a[i] * value } else { color[i] });
                        self.color[at] = raster::pack_argb(out);
                    }
                    _ => return self.set_error(GL_INVALID_ENUM),
                }
            }
        }
    }

    /// glClear's GL_ACCUM_BUFFER_BIT.
    pub fn clear_accum_buffer(&mut self) {
        let n = (self.width * self.height) as usize;
        if self.accum.len() != n {
            self.accum = vec![[0.0; 4]; n];
        }
        let rect = self.clip_rect();
        for y in rect.y0..rect.y1 {
            for x in rect.x0..rect.x1 {
                self.accum[(y as u32 * self.width + x as u32) as usize] = self.clear_accum;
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
