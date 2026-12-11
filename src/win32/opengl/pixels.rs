//! The raster position and what draws at it: glRasterPos and
//! glWindowPos, glDrawPixels, and glBitmap (which wglUseFontBitmaps'
//! display lists of glyphs call); and the pixel transfer the pixel
//! rectangles go through (glPixelTransfer's scale and bias, index shift
//! and offset, and glPixelMap's lookup tables).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::*;
use crate::win32::raster;

/// glCopyPixels' types (its GL_DEPTH_STENCIL is GL 3.0's format of that
/// name).
pub const GL_COLOR: u32 = 0x1800;
pub const GL_DEPTH: u32 = 0x1801;
pub const GL_STENCIL: u32 = 0x1802;

/// A pixel rectangle's depth (after the transfer) and stencil index
/// (before it), each there or not.
type DepthStencil = (Option<f32>, Option<i64>);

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

/// GL_PIXEL_MAP_I_TO_I, the first of the ten maps; GL_PIXEL_MAP_S_TO_S
/// is next, then I_TO_R, I_TO_G, I_TO_B, I_TO_A, R_TO_R, G_TO_G, B_TO_B
/// and A_TO_A.
pub const GL_PIXEL_MAP_I_TO_I: u32 = 0x0C70;
pub const GL_PIXEL_MAP_S_TO_S: u32 = 0x0C71;
pub const GL_PIXEL_MAP_I_TO_R: u32 = 0x0C72;
pub const GL_PIXEL_MAP_R_TO_R: u32 = 0x0C76;
pub const GL_PIXEL_MAP_A_TO_A: u32 = 0x0C79;
/// GL_MAX_PIXEL_MAP_TABLE.
pub const MAX_PIXEL_MAP: usize = 256;

pub const GL_MAP_COLOR: u32 = 0x0D10;
pub const GL_MAP_STENCIL: u32 = 0x0D11;
pub const GL_INDEX_SHIFT: u32 = 0x0D12;
pub const GL_INDEX_OFFSET: u32 = 0x0D13;
pub const GL_DEPTH_SCALE: u32 = 0x0D1E;
pub const GL_DEPTH_BIAS: u32 = 0x0D1F;
pub const GL_COLOR_INDEX: u32 = 0x1900;
pub const GL_STENCIL_INDEX: u32 = 0x1901;

/// glPixelTransfer's switches past scale and bias, and glPixelMap's
/// tables.
#[derive(Clone, Debug, PartialEq)]
pub struct PixelMaps {
    /// GL_MAP_COLOR: colours through the R_TO_R... maps.
    pub map_color: bool,
    /// GL_MAP_STENCIL: stencil indices through S_TO_S.
    pub map_stencil: bool,
    pub index_shift: i32,
    pub index_offset: i32,
    /// GL_DEPTH_SCALE and GL_DEPTH_BIAS: what depth components are
    /// multiplied by and then given (section 3.6.5, "Arithmetic on
    /// Components").
    pub depth_scale: f32,
    pub depth_bias: f32,
    /// The ten maps from GL_PIXEL_MAP_I_TO_I, each one entry at least
    /// (colour maps' entries clamped to [0, 1]).
    pub maps: [Vec<f32>; 10],
}

impl Default for PixelMaps {
    fn default() -> Self {
        PixelMaps { map_color: false, map_stencil: false, index_shift: 0, index_offset: 0, depth_scale: 1.0, depth_bias: 0.0, maps: core::array::from_fn(|_| vec![0.0]) }
    }
}

/// Whether a map holds colour components (else indices).
pub fn is_color_map(map: u32) -> bool {
    (GL_PIXEL_MAP_I_TO_R..=GL_PIXEL_MAP_A_TO_A).contains(&map)
}

impl PixelMaps {
    /// A map's table; None for a name that is not one.
    pub fn get(&self, map: u32) -> Option<&[f32]> {
        self.maps.get(map.checked_sub(GL_PIXEL_MAP_I_TO_I)? as usize).map(Vec::as_slice)
    }

    /// glPixelMap: the error it raises, if any.
    pub fn set(&mut self, map: u32, values: &[f32]) -> Result<(), u32> {
        let Some(slot) = map.checked_sub(GL_PIXEL_MAP_I_TO_I).and_then(|i| self.maps.get_mut(i as usize)) else {
            return Err(GL_INVALID_ENUM);
        };
        let n = values.len();
        // Maps looked up by an index are a power of two long.
        let indexed = map < GL_PIXEL_MAP_R_TO_R;
        if n == 0 || n > MAX_PIXEL_MAP || (indexed && !n.is_power_of_two()) {
            return Err(GL_INVALID_VALUE);
        }
        *slot = if is_color_map(map) { values.iter().map(|v| v.clamp(0.0, 1.0)).collect() } else { values.to_vec() };
        Ok(())
    }

    /// An index after GL_INDEX_SHIFT and GL_INDEX_OFFSET.
    pub fn shift(&self, index: i64) -> i64 {
        let shifted = match self.index_shift {
            s if s >= 0 => index << s.min(31),
            s => index >> (-s).min(31),
        };
        shifted + i64::from(self.index_offset)
    }

    /// A value of an index map at `index` (wrapped to the map's size).
    fn indexed(&self, map: u32, index: i64) -> f32 {
        let table = self.get(map).unwrap_or(&[0.0]);
        table[(index & (table.len() as i64 - 1)) as usize]
    }

    /// A colour index drawn into an RGBA buffer: shifted, offset, and
    /// looked up in the I_TO_R... maps.
    pub fn index_to_rgba(&self, index: i64) -> [f32; 4] {
        let i = self.shift(index);
        core::array::from_fn(|c| self.indexed(GL_PIXEL_MAP_I_TO_R + c as u32, i))
    }

    /// A stencil index: shifted, offset and, with GL_MAP_STENCIL, looked
    /// up in S_TO_S.
    pub fn stencil(&self, index: i64) -> i64 {
        let i = self.shift(index);
        if self.map_stencil {
            self.indexed(GL_PIXEL_MAP_S_TO_S, i).round() as i64
        } else {
            i
        }
    }

    /// A depth component through the pixel transfer: scaled, biased
    /// and clamped to [0, 1] (section 3.6.5's final conversion; NaN as 0).
    pub fn depth(&self, d: f32) -> f32 {
        let v = d * self.depth_scale + self.depth_bias;
        if v.is_nan() {
            0.0
        } else {
            v.clamp(0.0, 1.0)
        }
    }

    /// A colour component (0 red ... 3 alpha) looked up in its map.
    pub fn color(&self, component: usize, value: f32) -> f32 {
        let table = self.get(GL_PIXEL_MAP_R_TO_R + component as u32).unwrap_or(&[0.0]);
        let at = (value.clamp(0.0, 1.0) * (table.len() - 1) as f32).round() as usize;
        table[at.min(table.len() - 1)]
    }
}

impl Context {
    /// glRasterPos: an object position through the matrices; outside the
    /// clip volume the raster position is invalid.
    pub fn set_raster_pos(&mut self, position: [f32; 4]) {
        let mut v = self.current;
        v.position = position;
        let transformed = self.transform_vertex_public(&v);
        let clip = transformed.position;
        let w = clip[3];
        if w <= 0.0 || (0..3).any(|i| clip[i].abs() > w) {
            self.raster_pos = None;
            return;
        }
        let texcoord = core::array::from_fn(|i| transformed.values.get(4 + i).copied().unwrap_or(NO_TEXCOORD[i]));
        self.raster_extra = (texcoord, w);
        let [vx, vy, vw, vh] = self.viewport;
        let x = vx as f32 + (clip[0] / w + 1.0) * 0.5 * vw as f32;
        let y = vy as f32 + (clip[1] / w + 1.0) * 0.5 * vh as f32;
        let (n, f) = self.depth_range;
        let z = n + (clip[2] / w + 1.0) * 0.5 * (f - n);
        self.raster_pos = Some(([x, y, z], self.current.color));
        // A valid raster position is a selection hit.
        if self.picking.mode == super::select::GL_SELECT {
            self.picking.hit_at(z);
        }
    }

    /// glWindowPos: window coordinates as they are.
    pub fn set_window_pos(&mut self, position: [f32; 3]) {
        self.raster_pos = Some((position, self.current.color));
        self.raster_extra = (self.current.texcoord, 1.0);
        if self.picking.mode == super::select::GL_SELECT {
            self.picking.hit_at(position[2]);
        }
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
        let at = (row as u32 * self.width + x as u32) as usize;
        let packed = raster::pack_argb(color);
        self.color[at] = packed;
        // Into a multisample framebuffer: every sample (a pixel
        // rectangle's fragments cover the whole pixel).
        for plane in self.sample_buffers.iter_mut().flat_map(|s| s.planes.iter_mut()) {
            if let Some(p) = plane.color.get_mut(at) {
                *p = packed;
            }
        }
    }

    /// glDrawPixels: `texels` (0xAARRGGBB, bottom row first) with their
    /// lower left at the raster position.
    pub fn draw_pixels(&mut self, width: u32, height: u32, texels: &[u32]) {
        if self.picking() {
            return self.pixel_feedback(super::select::GL_DRAW_PIXEL_TOKEN);
        }
        let Some(([x, y, _], _)) = self.raster_pos else { return };
        let colors: Vec<[f32; 4]> = texels.iter().map(|&t| self.transfer(raster::unpack_argb(t))).collect();
        self.put_zoomed(x, y, width, height, &colors);
    }

    /// The pixel transfer of a colour: glPixelTransfer's scale and
    /// bias, clamped, then with GL_MAP_COLOR the R_TO_R... maps.
    pub fn transfer(&self, c: [f32; 4]) -> [f32; 4] {
        let c: [f32; 4] = core::array::from_fn(|i| (c[i] * self.pixel_scale[i] + self.pixel_bias[i]).clamp(0.0, 1.0));
        if !self.pixel_maps.map_color {
            return c;
        }
        core::array::from_fn(|i| self.pixel_maps.color(i, c[i]))
    }

    /// Whether the pixel transfer leaves colours as they are (reads of
    /// float buffers then keep values past [0, 1]).
    pub fn transfer_is_identity(&self) -> bool {
        self.pixel_scale == [1.0; 4] && self.pixel_bias == [0.0; 4] && !self.pixel_maps.map_color
    }

    /// glPixelTransfer of a name past scale and bias; false for a name
    /// it does not know.
    pub fn pixel_transfer(&mut self, pname: u32, value: f32) -> bool {
        let m = &mut self.pixel_maps;
        match pname {
            GL_MAP_COLOR => m.map_color = value != 0.0,
            GL_MAP_STENCIL => m.map_stencil = value != 0.0,
            GL_INDEX_SHIFT => m.index_shift = value as i32,
            GL_INDEX_OFFSET => m.index_offset = value as i32,
            GL_DEPTH_SCALE => m.depth_scale = value,
            GL_DEPTH_BIAS => m.depth_bias = value,
            _ => return false,
        }
        true
    }

    /// glDrawPixels of GL_COLOR_INDEX (as colours through the I_TO_R...
    /// maps) or GL_STENCIL_INDEX (into the stencil buffer, through the
    /// index shift and offset and S_TO_S): `indices` bottom row first.
    pub fn draw_indices(&mut self, stencil: bool, width: u32, height: u32, indices: &[i64]) {
        if self.picking() {
            return self.pixel_feedback(super::select::GL_DRAW_PIXEL_TOKEN);
        }
        let Some(([x, y, _], _)) = self.raster_pos else { return };
        if !stencil {
            let colors: Vec<[f32; 4]> = indices.iter().map(|&i| self.pixel_maps.index_to_rgba(i)).collect();
            return self.put_zoomed(x, y, width, height, &colors);
        }
        // Section 4.3.1: no stencil buffer, GL_INVALID_OPERATION.
        if !self.has_stencil {
            return self.set_error(GL_INVALID_OPERATION);
        }
        let values: Vec<Option<DepthStencil>> = indices.iter().map(|&i| Some((None, Some(i)))).collect();
        self.for_each_sample(|c| c.write_depth_stencil(x, y, width, height, &values));
    }

    /// glDrawPixels of GL_DEPTH_COMPONENT (`stencil` None) or
    /// GL_DEPTH_STENCIL: `depths` (and the stencil indices) bottom row
    /// first, each depth through GL_DEPTH_SCALE and GL_DEPTH_BIAS.
    ///
    /// The two are not alike (OpenGL 3.0 sections 3.7.5 and 4.3.1). Depth
    /// alone makes fragments: the raster colour with the given depth,
    /// through every per-fragment operation, the depth test among them,
    /// so the depth buffer changes only with the test on. Depth with
    /// stencil makes no fragments: like GL_STENCIL_INDEX, each pair is
    /// written where it falls (the scissor and the pixel ownership
    /// apply, nothing else), the stencil through the stencil write mask
    /// and the depth under glDepthMask whether or not the test is on.
    pub fn draw_depth(&mut self, width: u32, height: u32, depths: &[f32], stencil: Option<&[i64]>) {
        if stencil.is_some() && !self.has_stencil {
            return self.set_error(GL_INVALID_OPERATION);
        }
        if self.picking() {
            return self.pixel_feedback(super::select::GL_DRAW_PIXEL_TOKEN);
        }
        let Some(([x, y, _], _)) = self.raster_pos else { return };
        let depths: Vec<f32> = depths.iter().map(|&d| self.pixel_maps.depth(d)).collect();
        let Some(stencil) = stencil else {
            let cells: Vec<(i32, i32, f32)> = self.zoomed_cells(x, y, width, height).into_iter().filter_map(|(px, py, at)| Some((px, py, *depths.get(at)?))).collect();
            return self.raster_fragments(&cells);
        };
        let values: Vec<Option<DepthStencil>> = depths.iter().zip(stencil).map(|(&d, &s)| Some((Some(d), Some(s)))).collect();
        self.for_each_sample(|c| c.write_depth_stencil(x, y, width, height, &values));
    }

    /// Fragments at window pixels (x, y from the bottom) with their own
    /// depth, in the raster colour and texture coordinates
    /// (`pixel_fragments`).
    fn raster_fragments(&mut self, cells: &[(i32, i32, f32)]) {
        let Some((_, color)) = self.raster_pos else { return };
        let cells: Vec<(i32, i32, f32, [f32; 4])> = cells.iter().map(|&(x, y, z)| (x, y, z, color)).collect();
        let texcoord = self.raster_extra.0;
        self.pixel_fragments(&cells, texcoord);
    }

    /// Write depth and stencil pairs (`width` x `height`, bottom row
    /// first; None leaves a pixel as it is) with the lower left at
    /// window (x, y), under glPixelZoom, into the buffers there are now
    /// (one sample's, `for_each_sample`): within the framebuffer and the
    /// scissor, each stencil index through the index shift and offset
    /// and S_TO_S and then the front stencil write mask, each depth (as
    /// it is) unless glDepthMask(GL_FALSE).
    fn write_depth_stencil(&mut self, x: f32, y: f32, width: u32, height: u32, values: &[Option<DepthStencil>]) {
        let rect = self.clip_rect();
        let mask = (self.stencil_state.write_mask[0] & 0xFF) as u8;
        let depth_mask = self.depth_mask;
        if values.iter().flatten().any(|v| v.1.is_some()) {
            self.ensure_stencil();
        }
        for (px, py, i) in self.zoomed_cells(x, y, width, height) {
            let Some(Some((depth, index))) = values.get(i).copied() else { continue };
            let row = self.height as i32 - 1 - py;
            if px < rect.x0 || px >= rect.x1 || row < rect.y0 || row >= rect.y1 {
                continue;
            }
            let at = (row as u32 * self.width + px as u32) as usize;
            if let Some(index) = index {
                let value = (self.pixel_maps.stencil(index) & 0xFF) as u8;
                if let Some(slot) = self.stencil.get_mut(at) {
                    *slot = (*slot & !mask) | (value & mask);
                }
            }
            if let Some(d) = depth.filter(|_| depth_mask) {
                if let Some(slot) = self.depth.get_mut(at) {
                    *slot = d;
                }
            }
        }
    }

    /// The window pixels a `width` x `height` rectangle at (x, y) covers
    /// under glPixelZoom, each with the index of the pixel drawn there.
    fn zoomed_cells(&self, x: f32, y: f32, width: u32, height: u32) -> Vec<(i32, i32, usize)> {
        let (zx, zy) = self.pixel_zoom;
        let span = |a: f32, b: f32| {
            let (lo, hi) = (a.min(b), a.max(b));
            ((lo - 0.5).ceil() as i32)..((hi - 0.5).ceil() as i32)
        };
        let mut cells = Vec::new();
        for row in 0..height {
            let ys = span(y + zy * row as f32, y + zy * (row + 1) as f32);
            for column in 0..width {
                let xs = span(x + zx * column as f32, x + zx * (column + 1) as f32);
                for py in ys.clone() {
                    for px in xs.clone() {
                        cells.push((px, py, (row * width + column) as usize));
                    }
                }
            }
        }
        cells
    }

    /// Pixels (`width` x `height`, bottom row first) at window (x, y),
    /// each glPixelZoom's size (pixel (i, j) covers the window pixels
    /// whose centres fall in [x + zx·i, x + zx·(i + 1)), and so in y), as
    /// fragments at the raster position's depth (#342).
    fn put_zoomed(&mut self, x: f32, y: f32, width: u32, height: u32, colors: &[[f32; 4]]) {
        let Some(([_, _, z], _)) = self.raster_pos else { return };
        let cells: Vec<(i32, i32, f32, [f32; 4])> = self.zoomed_cells(x, y, width, height).into_iter().filter_map(|(px, py, at)| Some((px, py, z, *colors.get(at)?))).collect();
        let texcoord = self.raster_extra.0;
        self.pixel_fragments(&cells, texcoord);
    }

    /// glCopyPixels (OpenGL 2.1 section 4.3.3): the rectangle at (x, y)
    /// drawn at the raster position as glDrawPixels draws its kind of
    /// data. GL_COLOR from the read framebuffer, through the pixel
    /// transfer. GL_DEPTH as GL_DEPTH_COMPONENT: fragments of those
    /// depths, through GL_DEPTH_SCALE and GL_DEPTH_BIAS. GL_STENCIL as
    /// GL_STENCIL_INDEX, and GL 3.0's GL_DEPTH_STENCIL as that format:
    /// each sample of a multisample framebuffer copies its own. All of it
    /// comes from the read framebuffer (#343).
    pub fn copy_pixels(&mut self, x: i32, y: i32, width: u32, height: u32, kind: u32) {
        if !matches!(kind, GL_COLOR | GL_DEPTH | GL_STENCIL | super::packing::GL_DEPTH_STENCIL) {
            return self.set_error(GL_INVALID_ENUM);
        }
        // No stencil buffer to copy (section 4.3.3).
        if matches!(kind, GL_STENCIL | super::packing::GL_DEPTH_STENCIL) && !self.has_stencil {
            return self.set_error(GL_INVALID_OPERATION);
        }
        if self.picking() {
            return self.pixel_feedback(super::select::GL_COPY_PIXEL_TOKEN);
        }
        let Some(([rx, ry, _], _)) = self.raster_pos else { return };
        match kind {
            GL_DEPTH => {
                let depths: Vec<Option<f32>> = self.read_rect(x, y, width, height).iter().map(|v| v.map(|v| v.0)).collect();
                let cells: Vec<(i32, i32, f32)> = self
                    .zoomed_cells(rx, ry, width, height)
                    .into_iter()
                    .filter_map(|(px, py, at)| Some((px, py, self.pixel_maps.depth((*depths.get(at)?)?))))
                    .collect();
                self.raster_fragments(&cells);
            }
            GL_STENCIL | super::packing::GL_DEPTH_STENCIL if self.read_framebuffer != self.draw_framebuffer => {
                // From another framebuffer (#343): its values into every
                // sample.
                let both = kind == super::packing::GL_DEPTH_STENCIL;
                let values: Vec<Option<DepthStencil>> = self
                    .read_rect(x, y, width, height)
                    .iter()
                    .map(|v| v.map(|(d, s)| (both.then(|| self.pixel_maps.depth(d)), Some(i64::from(s)))))
                    .collect();
                self.for_each_sample(|c| c.write_depth_stencil(rx, ry, width, height, &values));
            }
            GL_STENCIL | super::packing::GL_DEPTH_STENCIL => {
                let both = kind == super::packing::GL_DEPTH_STENCIL;
                self.for_each_sample(|c| {
                    c.ensure_stencil();
                    let values: Vec<Option<DepthStencil>> = c
                        .source_rect(x, y, width, height)
                        .iter()
                        .map(|at| {
                            let at = (*at)?;
                            let s = i64::from(*c.stencil.get(at)?);
                            let d = if both { Some(c.pixel_maps.depth(*c.depth.get(at)?)) } else { None };
                            Some((d, Some(s)))
                        })
                        .collect();
                    c.write_depth_stencil(rx, ry, width, height, &values);
                });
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

    /// The read framebuffer's depth and stencil over the `width` x
    /// `height` rectangle at window (x, y), bottom row first (None
    /// outside it).
    fn read_rect(&self, x: i32, y: i32, width: u32, height: u32) -> Vec<Option<(f32, u8)>> {
        (0..height as i32).flat_map(|row| (0..width as i32).map(move |column| (x + column, y + row))).map(|(px, py)| self.read_depth_stencil(px, py)).collect()
    }

    /// Where each pixel of the `width` x `height` rectangle at window
    /// (x, y) is in the buffers drawn into (bottom row first; None
    /// outside them).
    fn source_rect(&self, x: i32, y: i32, width: u32, height: u32) -> Vec<Option<usize>> {
        let mut out = Vec::with_capacity((width * height) as usize);
        for row in 0..height as i32 {
            for column in 0..width as i32 {
                let (sx, sy) = (x + column, y + row);
                let inside = sx >= 0 && sy >= 0 && sx < self.width as i32 && sy < self.height as i32;
                out.push(inside.then(|| ((self.height as i32 - 1 - sy) as u32 * self.width + sx as u32) as usize));
            }
        }
        out
    }

    /// glAccum: the accumulation buffer (the window's size) against the
    /// colour buffer, within the scissor.
    pub fn accum_op(&mut self, op: u32, value: f32) {
        if self.picking() {
            return;
        }
        let n = (self.width * self.height) as usize;
        if self.accum.len() != n {
            self.accum = vec![[0.0; 4]; n];
        }
        let rect = self.clip_rect();
        for y in rect.y0..rect.y1 {
            for x in rect.x0..rect.x1 {
                let at = (y as u32 * self.width + x as u32) as usize;
                // A multisample framebuffer's resolved colour.
                let color = self.read(x, self.height as i32 - 1 - y).unwrap_or([0.0; 4]);
                let a = &mut self.accum[at];
                match op {
                    0x0100 => *a = core::array::from_fn(|i| a[i] + color[i] * value), // GL_ACCUM
                    0x0101 => *a = color.map(|c| c * value),                          // GL_LOAD
                    0x0103 => *a = a.map(|c| c * value),                              // GL_MULT
                    0x0104 => *a = a.map(|c| c + value),                              // GL_ADD
                    0x0102 => {
                        // GL_RETURN: through the colour write mask.
                        let a = *a;
                        let out: [f32; 4] = core::array::from_fn(|i| if self.blend.write_mask & (1 << i) != 0 { a[i] * value } else { color[i] });
                        self.put(x, self.height as i32 - 1 - y, out);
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
        if self.picking() {
            // Nothing drawn; the raster position moves all the same.
            self.pixel_feedback(super::select::GL_BITMAP_TOKEN);
            self.raster_pos = Some(([x + b.advance.0, y + b.advance.1, z], color));
            return;
        }
        // Fragments of the raster colour and depth where bits are set
        // (section 3.7), through the per-fragment operations (#342).
        let x0 = (x - b.origin.0).floor() as i32;
        let y0 = (y - b.origin.1).floor() as i32;
        let mut cells = Vec::new();
        for row in 0..b.height {
            for column in 0..b.width {
                if b.bit(column, row) {
                    cells.push((x0 + column as i32, y0 + row as i32, z, color));
                }
            }
        }
        if !cells.is_empty() {
            let texcoord = self.raster_extra.0;
            self.pixel_fragments(&cells, texcoord);
        }
        self.raster_pos = Some(([x + b.advance.0, y + b.advance.1, z], color));
    }
}
