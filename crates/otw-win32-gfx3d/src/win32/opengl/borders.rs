//! Texture borders (OpenGL 2.1 sections 3.8.1, 3.8.7 and 3.8.8, #279).
//!
//! glTexImage with a border `b` gives (w + 2b) x (h + 2b) texels (a 1D
//! image is bordered in s only, a 3D one in r too), but texture
//! coordinates address only the inner w x h: the image proper is texels
//! 0..w-1, and its border is texel -b on one side and w..w+b-1 on the
//! other. Border texels are read only where a filter reaches past the
//! image (GL_CLAMP and GL_LINEAR at the edge, GL_CLAMP_TO_BORDER), and
//! there they stand in for GL_TEXTURE_BORDER_COLOR; GL_REPEAT and
//! GL_CLAMP_TO_EDGE never read them.
//!
//! A bordered level keeps its inner image where any level keeps its
//! texels (so everything else, drawing into it, video, textureSize, reads
//! it as an ordinary w x h image), and the whole image as it was given,
//! border in, in `Texture::level_borders`, from which only the border
//! texels are read.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::Texture;
use super::textures::{Kind, SamplerParams, TexUpload, GL_TEXTURE_CUBE_MAP_POSITIVE_X};
use crate::win32::raster::{self, texture::cube_face};

const GL_REPEAT: u32 = 0x2901;
const GL_CLAMP: u32 = 0x2900;
const GL_CLAMP_TO_EDGE: u32 = 0x812F;
const GL_CLAMP_TO_BORDER: u32 = 0x812D;
const GL_MIRRORED_REPEAT: u32 = 0x8370;

/// A level's border: its width, and the level's whole image as it was
/// given (border in), bottom row first, layers (a 3D texture's slices
/// with their border ones, a cube map's six faces) after each other.
#[derive(Clone, Debug, PartialEq)]
pub struct Border {
    /// b: 0 or 1 (OpenGL 2.1 allows no other).
    pub width: u32,
    /// The whole image's width, height and layers, border in.
    pub size: [u32; 3],
    /// Its texels. The inner ones are the level's own (which drawing
    /// into it may since have changed): only the border ones are read.
    pub texels: Vec<[f32; 4]>,
}

/// Which of s, t and r a texture of `kind` has a border in (none for
/// the targets OpenGL 2.1 does not have: arrays, rectangles).
pub fn bordered_axes(kind: Kind) -> [bool; 3] {
    match kind {
        Kind::D1 => [true, false, false],
        Kind::D2 | Kind::Cube => [true, true, false],
        Kind::D3 => [true, true, true],
        Kind::Array1 | Kind::Array2 | Kind::Rect => [false; 3],
    }
}

impl Border {
    /// Its border in each of s, t and r.
    fn widths(&self, kind: Kind) -> [i32; 3] {
        bordered_axes(kind).map(|on| if on { self.width as i32 } else { 0 })
    }

    /// Texel (x, y, z) of layer `layer` (a cube map's face; 0 else), in
    /// the image's coordinates (the border at -b), when it has one.
    fn texel(&self, kind: Kind, layer: u32, x: i32, y: i32, z: i32) -> Option<[f32; 4]> {
        let [bx, by, bz] = self.widths(kind);
        let [w, h, d] = self.size.map(|v| v as i32);
        let (x, y) = (x + bx, y + by);
        // A cube map's layers are its faces (no border between them).
        let z = if kind == Kind::Cube { layer as i32 } else { z + bz };
        if x < 0 || y < 0 || z < 0 || x >= w || y >= h || z >= d {
            return None;
        }
        self.texels.get(((z * h + y) * w + x) as usize).copied()
    }

    fn texel_mut(&mut self, kind: Kind, layer: u32, x: i32, y: i32, z: i32) -> Option<&mut [f32; 4]> {
        let [bx, by, bz] = self.widths(kind);
        let [w, h, d] = self.size.map(|v| v as i32);
        let (x, y) = (x + bx, y + by);
        let z = if kind == Kind::Cube { layer as i32 } else { z + bz };
        if x < 0 || y < 0 || z < 0 || x >= w || y >= h || z >= d {
            return None;
        }
        self.texels.get_mut(((z * h + y) * w + x) as usize)
    }
}

/// One axis of a sample of a bordered image `n` texels long (OpenGL 2.1
/// sections 3.8.7 and 3.8.8): the texels it reads, each with its weight
/// (i from -b to n + b - 1 a texel; past that, the border colour).
fn axis(s: f32, n: u32, mode: u32, offset: i32, linear: bool) -> [(i32, f32); 2] {
    let size = n.max(1) as f32;
    let repeat = mode == GL_REPEAT;
    let s = match mode {
        GL_CLAMP => s.clamp(0.0, 1.0),
        GL_CLAMP_TO_EDGE => s.clamp(0.5 / size, 1.0 - 0.5 / size),
        GL_CLAMP_TO_BORDER => s.clamp(-0.5 / size, 1.0 + 0.5 / size),
        GL_MIRRORED_REPEAT => {
            let f = s - s.floor();
            if (s.floor() as i64).rem_euclid(2) == 0 {
                f
            } else {
                1.0 - f
            }
        }
        // GL_REPEAT: only the fraction (the integer part is ignored).
        _ => s - s.floor(),
    };
    let u = s * size + offset as f32;
    let wrap = |i: i32| if repeat { i.rem_euclid(n.max(1) as i32) } else { i };
    if !linear {
        // Equation 3.20: s of exactly 1 is the last texel, not the border.
        let i = if s == 1.0 && offset == 0 { n as i32 - 1 } else { u.floor() as i32 };
        return [(wrap(i), 1.0), (0, 0.0)];
    }
    let u = u - 0.5;
    let i0 = u.floor();
    let alpha = u - i0;
    let i0 = i0 as i32;
    [(wrap(i0), 1.0 - alpha), (wrap(i0 + 1), alpha)]
}

impl Texture {
    /// Level `level`'s border width (0: none).
    pub fn border_of(&self, level: usize) -> u32 {
        self.level_borders.get(level).and_then(Option::as_ref).map_or(0, |b| b.width)
    }

    /// Whether any level has a border.
    pub fn has_border(&self) -> bool {
        self.level_borders.iter().flatten().any(|b| b.width > 0)
    }

    fn border_slot(&mut self, level: usize) -> &mut Option<Border> {
        if self.level_borders.len() <= level {
            self.level_borders.resize(level + 1, None);
        }
        &mut self.level_borders[level]
    }

    /// A whole new image of `level` without a border (a cube map's
    /// face too: its faces' borders must match, section 3.8.10): the
    /// border the level had is gone.
    pub fn forget_border(&mut self, level: usize) {
        if let Some(slot) = self.level_borders.get_mut(level) {
            *slot = None;
        }
    }

    /// A whole image of border `up.border`: the border kept apart (as
    /// the whole image), and the upload of the inner image, which the
    /// level then keeps as any. None: the image is smaller than its two
    /// borders (GL_INVALID_VALUE).
    pub fn split_border(&mut self, up: TexUpload) -> Option<TexUpload> {
        let kind = Kind::of(up.target);
        let b = up.border;
        let axes = bordered_axes(kind);
        if b == 0 || axes == [false; 3] {
            return Some(up);
        }
        let [w, h, d] = up.size;
        let d = d.max(1);
        let inner = [0, 1, 2].map(|i| if axes[i] { [w, h, d][i].checked_sub(2 * b) } else { Some([w, h, d][i]) });
        let [Some(iw), Some(ih), Some(id)] = inner else { return None };
        let floats: Vec<[f32; 4]> = match &up.floats {
            Some(f) => f.clone(),
            None => up.texels.iter().map(|&t| raster::unpack_argb(t)).collect(),
        };
        let whole = (w * h * d) as usize;
        let at = |x: u32, y: u32, z: u32| ((z * h + y) * w + x) as usize;
        let [bx, by, bz] = axes.map(|on| if on { b } else { 0 });
        let mut texels = Vec::with_capacity((iw * ih * id) as usize);
        let mut inner_floats = up.floats.as_ref().map(|_| Vec::with_capacity((iw * ih * id) as usize));
        for z in 0..id {
            for y in 0..ih {
                for x in 0..iw {
                    let i = at(x + bx, y + by, z + bz);
                    texels.push(up.texels.get(i).copied().unwrap_or(0));
                    if let Some(f) = inner_floats.as_mut() {
                        f.push(floats.get(i).copied().unwrap_or([0.0; 4]));
                    }
                }
            }
        }
        let mut image = floats;
        image.resize(whole, [0.0; 4]);
        let level = up.level as usize;
        let face = up.target.wrapping_sub(GL_TEXTURE_CUBE_MAP_POSITIVE_X);
        let slot = self.border_slot(level);
        if face < 6 {
            // One face of six: the level's border keeps all of them.
            let size = [w, h, 6];
            if slot.as_ref().is_none_or(|s| s.size != size || s.width != b) {
                *slot = Some(Border { width: b, size, texels: vec![[0.0; 4]; whole * 6] });
            }
            if let Some(s) = slot.as_mut() {
                s.texels[face as usize * whole..(face as usize + 1) * whole].copy_from_slice(&image);
            }
        } else {
            *slot = Some(Border { width: b, size: [w, h, d], texels: image });
        }
        Some(TexUpload { size: [iw, ih, id], texels, floats: inner_floats, border: 0, ..up })
    }

    /// A sub-image's texel at (x, y, z) of `level` (`layer` a cube map's
    /// face) that falls in its border: written there. False when it is
    /// past the border too.
    pub fn write_border_texel(&mut self, level: usize, layer: u32, x: i32, y: i32, z: i32, value: [f32; 4]) -> bool {
        let kind = self.kind();
        match self.level_borders.get_mut(level).and_then(Option::as_mut).and_then(|b| b.texel_mut(kind, layer, x, y, z)) {
            Some(t) => {
                *t = value;
                true
            }
            None => false,
        }
    }

    /// Level `level`'s border in each of s, t and r.
    pub fn border_widths(&self, level: usize) -> [i32; 3] {
        self.level_borders.get(level).and_then(Option::as_ref).map_or([0; 3], |b| b.widths(self.kind()))
    }

    /// The texel (x, y) of slice `z` (a 3D texture's) or face `layer`
    /// (a cube map's) of `level`, in the image's coordinates: an inner
    /// one from the level, a border one from its border. None past both.
    pub fn texel_with_border(&self, level: usize, layer: u32, x: i32, y: i32, z: i32) -> Option<[f32; 4]> {
        let (w, h, texels) = self.level(level);
        let layers = self.layers_of(level) as i32;
        let slice = if self.kind() == Kind::Cube { layer as i32 } else { z };
        if x >= 0 && y >= 0 && slice >= 0 && (x as u32) < w && (y as u32) < h && slice < layers {
            let at = slice as usize * (w * h) as usize + (y as u32 * w + x as u32) as usize;
            if let (Some(d), 0) = (&self.depth, level) {
                let v = d.get(at).copied().unwrap_or(1.0);
                return Some([v, v, v, 1.0]);
            }
            return Some(match self.level_floats(level) {
                Some(f) => f.get(at).copied().unwrap_or([0.0; 4]),
                None => raster::unpack_argb(texels.get(at).copied().unwrap_or(0)),
            });
        }
        self.level_borders.get(level)?.as_ref()?.texel(self.kind(), layer, x, y, z)
    }

    /// Sample bordered level `level` (OpenGL 2.1 section 3.8.8): each
    /// axis wrapped as section 3.8.7 says, then the nearest texel or the
    /// 2 (4, 8) linear ones, a border texel where one falls in the
    /// border, the border colour past it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn sample_bordered(&self, p: &SamplerParams, level: usize, linear: bool, coord: [f32; 4], compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
        let (w, h, _) = self.level(level);
        let layers = self.layers_of(level);
        let kind = self.kind();
        let (layer, s, t, r) = match kind {
            Kind::Cube => {
                let (face, u, v) = cube_face(coord[0], coord[1], coord[2]);
                (face.min(layers - 1), u, Some(v), None)
            }
            Kind::D3 => (0, coord[0], Some(coord[1]), Some(coord[2])),
            Kind::D1 => (0, coord[0], None, None),
            _ => (0, coord[0], Some(coord[1]), None),
        };
        let one = [(0, 1.0), (0, 0.0)];
        let xs = axis(s, w, p.wrap[0], offset[0], linear);
        let ys = t.map_or(one, |t| axis(t, h, p.wrap[1], offset[1], linear));
        let zs = r.map_or(one, |r| axis(r, layers, p.wrap[2], offset[2], linear));
        let shadow = |texel: [f32; 4]| -> [f32; 4] {
            match compare {
                Some(reference) => {
                    let pass = raster::Compare::from_index(p.compare_func.wrapping_sub(0x200)).test(reference.clamp(0.0, 1.0), texel[0]);
                    [if pass { 1.0 } else { 0.0 }; 4]
                }
                None => texel,
            }
        };
        let mut out = [0.0; 4];
        for &(z, wz) in &zs {
            for &(y, wy) in &ys {
                for &(x, wx) in &xs {
                    let weight = wx * wy * wz;
                    if weight == 0.0 {
                        continue;
                    }
                    let texel = shadow(self.texel_with_border(level, layer, x, y, z).unwrap_or(p.border));
                    for i in 0..4 {
                        out[i] += texel[i] * weight;
                    }
                }
            }
        }
        out
    }

    /// The four texels of a bordered level `gather` reads.
    pub(super) fn gather_bordered(&self, p: &SamplerParams, level: usize, coord: [f32; 4], offset: [i32; 3]) -> [[f32; 4]; 4] {
        let (w, h, _) = self.level(level);
        let layers = self.layers_of(level);
        let (layer, s, t) = match self.kind() {
            Kind::Cube => {
                let (face, u, v) = cube_face(coord[0], coord[1], coord[2]);
                (face.min(layers - 1), u, v)
            }
            _ => (0, coord[0], coord[1]),
        };
        let [(x0, _), (x1, _)] = axis(s, w, p.wrap[0], offset[0], true);
        let [(y0, _), (y1, _)] = axis(t, h, p.wrap[1], offset[1], true);
        [(x0, y1), (x1, y1), (x1, y0), (x0, y0)].map(|(x, y)| self.texel_with_border(level, layer, x, y, 0).unwrap_or(p.border))
    }

    /// Level `level` as glGetTexImage returns it: its whole image, border
    /// in (width, height, layers), of all its layers or one (a cube
    /// map's face).
    pub fn image_with_border(&self, level: usize, layer: Option<u32>) -> ([u32; 3], Vec<[f32; 4]>) {
        let (w, h, _) = self.level(level);
        let kind = self.kind();
        let [bx, by, bz] = self.border_widths(level);
        let layers = self.layers_of(level);
        let (layers, slices): (Vec<u32>, i32) = match (kind, layer) {
            (Kind::Cube, Some(face)) => (vec![face.min(layers - 1)], 1),
            (Kind::Cube, None) => ((0..layers).collect(), 1),
            (Kind::D3, _) => (vec![0], layers as i32),
            _ => ((0..layers).collect(), 1),
        };
        let (fw, fh, fd) = (w as i32 + 2 * bx, h as i32 + 2 * by, slices + 2 * bz);
        let mut out = Vec::with_capacity((fw * fh * fd) as usize * layers.len());
        for &l in &layers {
            for z in -bz..slices + bz {
                for y in -by..h as i32 + by {
                    for x in -bx..w as i32 + bx {
                        // An array's layers (and a 2D texture's one) are
                        // layers here, a 3D texture's slices are z.
                        let (layer, z) = if kind == Kind::D3 || kind == Kind::Cube { (l, z) } else { (0, l as i32) };
                        out.push(self.texel_with_border(level, layer, x, y, z).unwrap_or([0.0; 4]));
                    }
                }
            }
        }
        ([fw as u32, fh as u32, (fd as usize * layers.len()) as u32], out)
    }

    /// glGenerateMipmap of a bordered base level: each level made from
    /// it has a border as wide (section 3.8.8), its border texels the
    /// box filter of the level before's along the edge.
    pub(super) fn derive_borders(&mut self, base: usize) {
        self.level_borders.truncate(base + 1);
        let Some(first) = self.level_borders.get(base).and_then(Option::as_ref) else { return };
        let b = first.width as i32;
        let kind = self.kind();
        let axes = bordered_axes(kind);
        let layers_apart = kind == Kind::Cube || !axes[2];
        // Level n is `levels[n - 1]`.
        for level in base + 1..=self.levels.len() {
            let (pw, ph, _) = self.level(level - 1);
            let (w, h, _) = self.level(level);
            let (pd, d) = (self.layers_of(level - 1) as i32, self.layers_of(level) as i32);
            let sizes = [(pw as i32, w as i32), (ph as i32, h as i32), (pd, d)];
            let width = |i: usize| if axes[i] { b } else { 0 };
            // The texels of the level before a texel of this one is the
            // box of: a border texel the border one at its place, an
            // inner one the two under it (an unhalved axis: itself).
            let sources = |i: usize, at: i32| -> Vec<i32> {
                let (before, now) = sizes[i];
                if at < 0 {
                    return vec![at];
                }
                if at >= now {
                    return vec![before + (at - now)];
                }
                if before == now {
                    return vec![at];
                }
                vec![2 * at, (2 * at + 1).min(before - 1)]
            };
            let full = [w as i32 + 2 * width(0), h as i32 + 2 * width(1), d + 2 * width(2)];
            let mut texels = Vec::with_capacity((full[0] * full[1] * full[2]) as usize);
            for z in -width(2)..d + width(2) {
                for y in -width(1)..h as i32 + width(1) {
                    for x in -width(0)..w as i32 + width(0) {
                        let (zs, ys, xs) = (if layers_apart { vec![z] } else { sources(2, z) }, sources(1, y), sources(0, x));
                        let n = (zs.len() * ys.len() * xs.len()) as f32;
                        let mut sum = [0.0f32; 4];
                        for &sz in &zs {
                            for &sy in &ys {
                                for &sx in &xs {
                                    let (layer, slice) = if kind == Kind::Cube { (sz as u32, 0) } else { (0, sz) };
                                    let t = self.texel_with_border(level - 1, layer, sx, sy, slice).unwrap_or([0.0; 4]);
                                    for i in 0..4 {
                                        sum[i] += t[i] / n;
                                    }
                                }
                            }
                        }
                        texels.push(sum);
                    }
                }
            }
            *self.border_slot(level) = Some(Border { width: b as u32, size: full.map(|v| v as u32), texels });
        }
    }
}
