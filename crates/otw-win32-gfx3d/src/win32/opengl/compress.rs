//! Compressed texture images read back (glGetCompressedTexImage, OpenGL
//! 2.1 section 6.1.4, #328). A level OTW was given as blocks
//! (glCompressedTexImage) is kept as decoded texels, which is what it
//! samples; the blocks are kept beside it and given back as they came,
//! byte for byte, while the level still holds what they decode to. A
//! level that was not given as blocks, or has changed since
//! (glTexImage of a compressed internal format, glTexSubImage,
//! glCopyTexImage, rendering into it, mipmap generation), is encoded
//! again from its texels here: S3TC (BC1-BC3), RGTC (BC4, BC5) and BPTC
//! (BC7, in its mode 6), sRGB forms included.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::{Context, Texture, GL_INVALID_OPERATION, GL_INVALID_VALUE};
use crate::win32::d3d11::bc::{self, *};
use crate::win32::raster;

/// A layer of a level's blocks as they were given, with what tells
/// whether the level still holds them: its internal format and size and
/// a hash of its texels then.
#[derive(Clone, Debug, PartialEq)]
pub struct KeptBlocks {
    pub level: u32,
    pub layer: u32,
    pub internal: u32,
    pub hash: u64,
    pub data: Vec<u8>,
}

/// A hash of a layer's texels and its size (as FNV-1a, but two texels a
/// step, their product's high bits folded in: a 4096x4096 level has 64
/// million bytes).
pub fn texels_hash(width: u32, height: u32, texels: &[u32]) -> u64 {
    let step = |h: u64, a: u32, b: u32| {
        let h = (h ^ (u64::from(a) | u64::from(b) << 32)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        h ^ (h >> 32)
    };
    let pairs = texels.chunks_exact(2);
    let last = pairs.remainder().first().copied().unwrap_or(0);
    let h = pairs.fold(step(0xcbf2_9ce4_8422_2325, width, height), |h, pair| step(h, pair[0], pair[1]));
    step(h, last, texels.len() as u32)
}

impl Texture {
    /// Level `level`'s layer `layer`: its width, height and texels
    /// (None when it has no such layer).
    pub fn layer_texels(&self, level: usize, layer: u32) -> Option<(u32, u32, &[u32])> {
        let (w, h, texels) = self.level(level);
        let n = (w * h) as usize;
        if n == 0 {
            return None;
        }
        Some((w, h, texels.get(layer as usize * n..(layer as usize + 1) * n)?))
    }

    /// Keep `data`, the blocks a layer of a level was just given as (a
    /// whole layer's, of internal format `internal`), against what the
    /// layer holds now.
    pub fn keep_blocks(&mut self, level: u32, layer: u32, internal: u32, data: Vec<u8>) {
        let Some((w, h, texels)) = self.layer_texels(level as usize, layer) else { return };
        let hash = texels_hash(w, h, texels);
        self.compressed_blocks.retain(|k| (k.level, k.layer) != (level, layer));
        self.compressed_blocks.push(KeptBlocks { level, layer, internal, hash, data });
    }

    /// A layer of a level as blocks of `internal`: those it was given
    /// when it still holds them, else its texels encoded.
    pub fn layer_blocks(&self, level: u32, layer: u32, internal: u32) -> Option<Vec<u8>> {
        let (w, h, texels) = self.layer_texels(level as usize, layer)?;
        let hash = texels_hash(w, h, texels);
        let kept = self.compressed_blocks.iter().find(|k| (k.level, k.layer) == (level, layer) && k.internal == internal && k.hash == hash);
        match kept {
            Some(k) => Some(k.data.clone()),
            None => encode(internal, texels, w, h),
        }
    }
}

/// Images of fewer texels are decoded on one thread.
const WORTH_SPLITTING: usize = 1 << 16;

/// The texels of block-compressed `data`, a `size` image of `internal`:
/// what `textures::decode_compressed` gives, packed, without the floats
/// of the whole image between (16 bytes a texel), and on the processors
/// when it is big. None for a format that is not one of blocks.
pub fn decode(internal: u32, data: &[u8], size: [u32; 3]) -> Option<Vec<u32>> {
    let (format, opaque) = super::textures::compressed_format(internal)?;
    let block = block_bytes(format)?;
    let [w, h, d] = size.map(|n| n.max(1) as usize);
    let count = w.saturating_mul(h).saturating_mul(d);
    if count > DECODED_TEXELS_LARGEST {
        return Some(Vec::new());
    }
    // One channel (RGTC1) reads as red; two (RGTC2) as red and green.
    let packed = |[r, g, b, a]: [f32; 4]| {
        raster::pack_argb(match internal {
            0x8DBB | 0x8DBC => [r, 0.0, 0.0, 1.0],
            0x8DBD | 0x8DBE => [r, g, 0.0, 1.0],
            _ => [r, g, b, if opaque { 1.0 } else { a }],
        })
    };
    // Blocks the data does not reach are zeros.
    let mut out = vec![packed([0.0; 4]); count];
    let row_bytes = w.div_ceil(4) * block;
    // A row of blocks of a layer (the last one may be cut short): its
    // place in the data, and its rows of texels.
    let rows = |(at, texels): (usize, &mut [u32])| {
        for (bx, bytes) in data.get(at * row_bytes..).unwrap_or_default().chunks_exact(block).take(w.div_ceil(4)).enumerate() {
            let decoded = bc::decode(format, bytes);
            for (y, row) in texels.chunks_mut(w).enumerate() {
                for (x, texel) in row.iter_mut().skip(4 * bx).take(4).enumerate() {
                    *texel = packed(decoded[x + 4 * y]);
                }
            }
        }
    };
    let parts = out.chunks_mut(w * h).flat_map(|layer| layer.chunks_mut(4 * w)).enumerate();
    if count < WORTH_SPLITTING {
        parts.for_each(rows);
    } else {
        let parts: Vec<std::sync::Mutex<Option<(usize, &mut [u32])>>> = parts.map(|part| std::sync::Mutex::new(Some(part))).collect();
        crate::platform::parallel::run(parts.len(), &|i| {
            if let Some(part) = parts[i].lock().unwrap_or_else(|p| p.into_inner()).take() {
                rows(part);
            }
        });
    }
    Some(out)
}

/// The layer a compressed upload to `target` goes to when it is one
/// (a cube map's face), and the texture bound to it.
fn upload_texture(c: &Context, target: u32) -> (u32, Option<u32>) {
    let face = target.wrapping_sub(super::textures::GL_TEXTURE_CUBE_MAP_POSITIVE_X);
    (c.bound_to(super::textures::binding_target(target)), (face < 6).then_some(face))
}

impl Context {
    /// The errors of glCompressedTexImage (`offset` None) and
    /// glCompressedTexSubImage of `internal` (the sub-image's `format`)
    /// for a `size` image of `image_size` bytes (#344; OpenGL 2.1
    /// section 3.8.3, EXT_texture_compression_s3tc, ARB_texture_compression_rgtc
    /// and _bptc): GL_INVALID_ENUM for a format OTW does not take;
    /// GL_INVALID_VALUE when `image_size` is not the blocks' size or a
    /// sub-image passes the level; GL_INVALID_OPERATION for a sub-image of
    /// a level that has no image or another format, or that does not
    /// start on a block, or ends inside a block short of the level's edge.
    pub fn compressed_error(&self, target: u32, level: u32, internal: u32, size: [u32; 3], offset: Option<[i32; 3]>, image_size: u32) -> Option<u32> {
        let [w, h, d] = size;
        let Some(want) = super::proxy::compressed_image_size(internal, w, h, d) else { return Some(super::context::GL_INVALID_ENUM) };
        let Some([x, y, z]) = offset else {
            return (image_size != want).then_some(GL_INVALID_VALUE);
        };
        let (name, face) = upload_texture(self, target);
        let Some(image) = self.textures.get(&name).and_then(|t| t.level_image(level as usize)) else { return Some(GL_INVALID_OPERATION) };
        let layers = if face.is_some() { 1 } else { image.layers };
        let past = |at: i32, n: u32, end: u32| at < 0 || at as i64 + i64::from(n) > i64::from(end);
        if past(x, w, image.width) || past(y, h, image.height) || past(z, d, layers) {
            return Some(GL_INVALID_VALUE);
        }
        if image.internal != internal {
            return Some(GL_INVALID_OPERATION);
        }
        let ragged = |at: i32, n: u32, end: u32| at % 4 != 0 || (n % 4 != 0 && at as u32 + n != end);
        if ragged(x, w, image.width) || ragged(y, h, image.height) {
            return Some(GL_INVALID_OPERATION);
        }
        (image_size != want).then_some(GL_INVALID_VALUE)
    }

    /// Before glCompressedTexSubImage of `target`'s level `level`: the
    /// blocks of each layer it changes (as many as `size` is deep from the
    /// offset's z, or a cube map's face) as they are
    /// (`Texture::layer_blocks`), for `keep_compressed` to patch. A layer
    /// all of whose blocks it gives is not encoded for that (#2981:
    /// PrusaSlicer makes its print bed's levels empty and then gives each
    /// whole): zeros stand for them.
    pub fn blocks_before(&self, target: u32, level: u32, offset: [i32; 3], size: [u32; 3]) -> Vec<Option<Vec<u8>>> {
        let [width, height, depth] = size;
        let (name, face) = upload_texture(self, target);
        let Some(t) = self.textures.get(&name) else { return Vec::new() };
        let Some(internal) = t.level_image(level as usize).map(|i| i.internal) else { return Vec::new() };
        let layers: Vec<u32> = match face {
            Some(face) => vec![face],
            None => (0..depth.max(1)).map(|i| offset[2].max(0) as u32 + i).collect(),
        };
        let whole = |layer: u32| offset[0] == 0 && offset[1] == 0 && t.layer_texels(level as usize, layer).is_some_and(|(w, h, _)| (w, h) == (width, height));
        let bytes = super::proxy::compressed_image_size(internal, width, height, 1).unwrap_or(0) as usize;
        layers.into_iter().map(|layer| if whole(layer) { Some(vec![0; bytes]) } else { t.layer_blocks(level, layer, internal) }).collect()
    }

    /// After glCompressedTexImage (`offset` None) or glCompressedTexSubImage
    /// of `raw`, blocks of `internal` for a `size` image: keep them with
    /// the level, each layer's apart (a sub-image's patched into
    /// `before`, each layer's blocks before it, when it starts on a block).
    #[allow(clippy::too_many_arguments)]
    pub fn keep_compressed(&mut self, target: u32, level: u32, internal: u32, size: [u32; 3], offset: Option<[i32; 3]>, raw: &[u8], before: Vec<Option<Vec<u8>>>) {
        let Some(block) = super::proxy::compressed_block_bytes(internal) else { return };
        let block = block as usize;
        let (name, face) = upload_texture(self, target);
        let Some(t) = self.textures.get_mut(&name) else { return };
        let layer_bytes = (size[0].div_ceil(4) * size[1].div_ceil(4)) as usize * block;
        let Some([x, y, z]) = offset else {
            let layers = if face.is_some() { 1 } else { size[2].max(1) };
            for i in 0..layers {
                let Some(data) = raw.get(i as usize * layer_bytes..(i as usize + 1) * layer_bytes) else { return };
                t.keep_blocks(level, face.unwrap_or(i), internal, data.to_vec());
            }
            return;
        };
        if x < 0 || y < 0 || x % 4 != 0 || y % 4 != 0 {
            return;
        }
        let (rw, rh) = (size[0].div_ceil(4) as usize, size[1].div_ceil(4) as usize);
        let (bx, by) = (x as usize / 4, y as usize / 4);
        for (i, before) in before.into_iter().enumerate() {
            let layer = face.unwrap_or(z.max(0) as u32 + i as u32);
            let (Some(mut blocks), Some(region)) = (before, raw.get(i * layer_bytes..(i + 1) * layer_bytes)) else { continue };
            let Some((lw, _, _)) = t.layer_texels(level as usize, layer) else { continue };
            let per_row = lw.div_ceil(4) as usize;
            for row in 0..rh {
                for column in 0..rw {
                    if bx + column >= per_row {
                        continue;
                    }
                    let to = ((by + row) * per_row + bx + column) * block;
                    let from = (row * rw + column) * block;
                    if let (Some(dst), Some(src)) = (blocks.get_mut(to..to + block), region.get(from..from + block)) {
                        dst.copy_from_slice(src);
                    }
                }
            }
            t.keep_blocks(level, layer, internal, blocks);
        }
    }
}

/// Encode a `width` x `height` image of 0xAARRGGBB texels (rows in
/// OpenGL's order) as blocks of compressed internal format `internal`,
/// rows of blocks in the same order (`decode_compressed`'s inverse, up
/// to the format's loss). None: not a format OTW encodes.
pub fn encode(internal: u32, texels: &[u32], width: u32, height: u32) -> Option<Vec<u8>> {
    let (format, opaque) = super::textures::compressed_format(internal)?;
    let srgb = matches!(format, BC1_UNORM_SRGB | BC2_UNORM_SRGB | BC3_UNORM_SRGB | BC7_UNORM_SRGB);
    let (w, h) = (width.max(1) as usize, height.max(1) as usize);
    let mut out = Vec::new();
    for by in 0..h.div_ceil(4) {
        for bx in 0..w.div_ceil(4) {
            // Past the image's edge: its last row and column again.
            let block: [[f32; 4]; 16] = core::array::from_fn(|i| {
                let (x, y) = ((bx * 4 + i % 4).min(w - 1), (by * 4 + i / 4).min(h - 1));
                let mut c = raster::unpack_argb(texels.get(y * w + x).copied().unwrap_or(0));
                if srgb {
                    for v in &mut c[..3] {
                        *v = linear_to_srgb(*v);
                    }
                }
                c
            });
            match format {
                BC1_UNORM | BC1_UNORM_SRGB => out.extend_from_slice(&bc1(&block, !opaque)),
                BC2_UNORM | BC2_UNORM_SRGB => {
                    let mut alpha = 0u64;
                    for (i, t) in block.iter().enumerate() {
                        alpha |= ((t[3].clamp(0.0, 1.0) * 15.0).round() as u64) << (4 * i);
                    }
                    out.extend_from_slice(&alpha.to_le_bytes());
                    out.extend_from_slice(&colour(&block));
                }
                BC3_UNORM | BC3_UNORM_SRGB => {
                    out.extend_from_slice(&channel(&block.map(|t| t[3]), false));
                    out.extend_from_slice(&colour(&block));
                }
                BC4_UNORM | BC4_SNORM => out.extend_from_slice(&channel(&block.map(|t| t[0]), format == BC4_SNORM)),
                BC5_UNORM | BC5_SNORM => {
                    out.extend_from_slice(&channel(&block.map(|t| t[0]), format == BC5_SNORM));
                    out.extend_from_slice(&channel(&block.map(|t| t[1]), format == BC5_SNORM));
                }
                _ => out.extend_from_slice(&bc7_mode6(&block)),
            }
        }
    }
    Some(out)
}

fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// The two ends of a block's colours (`n` channels of each texel) along
/// the axis they spread most along (the principal axis, by power
/// iteration on their covariance): the texels' projections' extremes.
fn ends(block: &[[f32; 4]; 16], n: usize) -> ([f32; 4], [f32; 4]) {
    let mut mean = [0.0f32; 4];
    for t in block {
        for c in 0..n {
            mean[c] += t[c] / 16.0;
        }
    }
    let mut cov = [[0.0f32; 4]; 4];
    for t in block {
        for i in 0..n {
            for j in 0..n {
                cov[i][j] += (t[i] - mean[i]) * (t[j] - mean[j]);
            }
        }
    }
    let mut axis = [1.0f32; 4];
    for _ in 0..8 {
        let mut next = [0.0f32; 4];
        for i in 0..n {
            for j in 0..n {
                next[i] += cov[i][j] * axis[j];
            }
        }
        let len = next[..n].iter().map(|v| v * v).sum::<f32>().sqrt();
        if len < 1e-12 {
            break;
        }
        axis = next.map(|v| v / len);
    }
    let project = |t: &[f32; 4]| (0..n).map(|c| (t[c] - mean[c]) * axis[c]).sum::<f32>();
    let (mut lo, mut hi) = (block[0], block[0]);
    let (mut lo_p, mut hi_p) = (project(&block[0]), project(&block[0]));
    for t in block {
        let p = project(t);
        if p < lo_p {
            (lo, lo_p) = (*t, p);
        }
        if p > hi_p {
            (hi, hi_p) = (*t, p);
        }
    }
    (hi, lo)
}

fn distance(a: &[f32; 4], b: &[f32; 4], n: usize) -> f32 {
    (0..n).map(|c| (a[c] - b[c]) * (a[c] - b[c])).sum()
}

fn to565(c: &[f32; 4]) -> u16 {
    let q = |v: f32, max: f32| (v.clamp(0.0, 1.0) * max).round() as u16;
    (q(c[0], 31.0) << 11) | (q(c[1], 63.0) << 5) | q(c[2], 31.0)
}

fn from565(v: u16) -> [f32; 4] {
    [f32::from((v >> 11) & 31) / 31.0, f32::from((v >> 5) & 63) / 63.0, f32::from(v & 31) / 31.0, 1.0]
}

/// A BC1 block: four colours, or with `alpha` and a texel under half
/// alpha, three and transparent black (c0 <= c1).
fn bc1(block: &[[f32; 4]; 16], alpha: bool) -> [u8; 8] {
    if alpha && block.iter().any(|t| t[3] < 0.5) {
        let opaque: Vec<[f32; 4]> = block.iter().copied().filter(|t| t[3] >= 0.5).collect();
        let (a, b) = if opaque.is_empty() {
            ([0.0; 4], [0.0; 4])
        } else {
            let mut padded = [opaque[0]; 16];
            padded[..opaque.len()].copy_from_slice(&opaque);
            ends(&padded, 3)
        };
        let (mut c0, mut c1) = (to565(&a), to565(&b));
        if c0 > c1 {
            core::mem::swap(&mut c0, &mut c1);
        }
        let (e0, e1) = (from565(c0), from565(c1));
        let mid: [f32; 4] = core::array::from_fn(|i| (e0[i] + e1[i]) / 2.0);
        let palette = [e0, e1, mid];
        let mut indices = 0u32;
        for (i, t) in block.iter().enumerate() {
            let index = if t[3] < 0.5 { 3 } else { nearest(&palette, t, 3) };
            indices |= index << (2 * i);
        }
        return colour_bytes(c0, c1, indices);
    }
    colour(block)
}

/// The colour half of BC1/2/3 in its four-colour mode (c0 > c1; equal
/// ends are one colour, index 0).
fn colour(block: &[[f32; 4]; 16]) -> [u8; 8] {
    let (a, b) = ends(block, 3);
    let (mut c0, mut c1) = (to565(&a), to565(&b));
    if c0 < c1 {
        core::mem::swap(&mut c0, &mut c1);
    }
    if c0 == c1 {
        return colour_bytes(c0, c1, 0);
    }
    let (e0, e1) = (from565(c0), from565(c1));
    let palette = [e0, e1, core::array::from_fn(|i| (2.0 * e0[i] + e1[i]) / 3.0), core::array::from_fn(|i| (e0[i] + 2.0 * e1[i]) / 3.0)];
    let mut indices = 0u32;
    for (i, t) in block.iter().enumerate() {
        indices |= nearest(&palette, t, 3) << (2 * i);
    }
    colour_bytes(c0, c1, indices)
}

fn colour_bytes(c0: u16, c1: u16, indices: u32) -> [u8; 8] {
    let mut out = [0u8; 8];
    out[..2].copy_from_slice(&c0.to_le_bytes());
    out[2..4].copy_from_slice(&c1.to_le_bytes());
    out[4..].copy_from_slice(&indices.to_le_bytes());
    out
}

fn nearest(palette: &[[f32; 4]], t: &[f32; 4], n: usize) -> u32 {
    let mut best = (f32::MAX, 0);
    for (i, p) in palette.iter().enumerate() {
        let d = distance(p, t, n);
        if d < best.0 {
            best = (d, i as u32);
        }
    }
    best.1
}

/// A BC4 block (BC3's alpha, each half of BC5): one channel in its
/// eight-value mode (e0 > e1), or one value (e0 == e1, index 0).
/// `signed`: SNORM, the ends as signed bytes of 127ths.
fn channel(values: &[f32; 16], signed: bool) -> [u8; 8] {
    let quantize = |v: f32| -> i32 {
        if signed {
            (v.clamp(-1.0, 1.0) * 127.0).round() as i32
        } else {
            (v.clamp(0.0, 1.0) * 255.0).round() as i32
        }
    };
    let q: [i32; 16] = values.map(quantize);
    let (e0, e1) = (*q.iter().max().unwrap_or(&0), *q.iter().min().unwrap_or(&0));
    let byte = |e: i32| if signed { e as i8 as u8 } else { e as u8 };
    let mut out = [byte(e0), byte(e1), 0, 0, 0, 0, 0, 0];
    if e0 == e1 {
        return out;
    }
    // Palette entry i (1..7): ((7 - i) e0 + i e1) / 7; index 0 is e0, 1
    // e1, 2..7 the inner ones.
    let mut bits = 0u64;
    for (k, &v) in q.iter().enumerate() {
        let step = (e0 - v) as f32 * 7.0 / (e0 - e1) as f32;
        let i = step.round() as u64;
        let index = match i {
            0 => 0,
            7 => 1,
            i => i + 1,
        };
        bits |= index << (3 * k);
    }
    out[2..].copy_from_slice(&bits.to_le_bytes()[..6]);
    out
}

const WEIGHTS4: [u32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

/// A BC7 block in mode 6: one subset, RGBA ends of seven bits and a
/// P-bit each, four-bit indices (the first texel's three: its top bit
/// is zero, so the ends are swapped when it would be one).
fn bc7_mode6(block: &[[f32; 4]; 16]) -> [u8; 16] {
    let (a, b) = ends(block, 4);
    // Each end as seven bits and a P-bit: the P-bit the most common low
    // bit of its channels, the seven bits the nearest with that bit.
    let quantize = |e: [f32; 4]| -> ([u32; 4], u32) {
        let bytes = e.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u32);
        let p = u32::from(bytes.iter().filter(|&&v| v & 1 == 1).count() >= 2);
        (bytes.map(|v| ((v as i32 - p as i32 + 1) / 2).clamp(0, 127) as u32), p)
    };
    let (mut q0, mut p0) = quantize(a);
    let (mut q1, mut p1) = quantize(b);
    let widen = |q: [u32; 4], p: u32| q.map(|v| (v << 1) | p);
    let palette = |e0: [u32; 4], e1: [u32; 4]| -> Vec<[f32; 4]> {
        WEIGHTS4.iter().map(|&w| core::array::from_fn(|c| (((64 - w) * e0[c] + w * e1[c] + 32) >> 6) as f32 / 255.0)).collect()
    };
    let colours = palette(widen(q0, p0), widen(q1, p1));
    let mut indices: [u32; 16] = core::array::from_fn(|i| nearest(&colours, &block[i], 4));
    if indices[0] >= 8 {
        core::mem::swap(&mut q0, &mut q1);
        core::mem::swap(&mut p0, &mut p1);
        indices = indices.map(|i| 15 - i);
    }
    let mut bits = 0u128;
    let mut at = 0u32;
    let mut put = |value: u32, count: u32| {
        bits |= u128::from(value & ((1 << count) - 1)) << at;
        at += count;
    };
    put(1 << 6, 7);
    for c in 0..4 {
        put(q0[c], 7);
        put(q1[c], 7);
    }
    put(p0, 1);
    put(p1, 1);
    for (i, &index) in indices.iter().enumerate() {
        put(index, if i == 0 { 3 } else { 4 });
    }
    bits.to_le_bytes()
}
