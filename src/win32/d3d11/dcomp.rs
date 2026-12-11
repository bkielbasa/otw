//! DirectComposition's visual tree and how a target's picture is made
//! from it (#206). The COM side (the device, targets, visuals, clips) is
//! in `api`; this is the tree's data and the composition.
//!
//! A visual has an offset, a 2D transform, a clip, content (a swap chain
//! for composition) and children in z-order, bottom first. A point of a
//! visual's own space goes to its parent's as `transform(p) + offset`,
//! and its clip (a rectangle in its own space, applied before the
//! transform, as DirectComposition does) holds for its content and its
//! children. Composing a target walks its root's tree into a list of
//! [`Layer`]s, each a picture placed and clipped in the target's space,
//! and [`compose`] draws them bottom first.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// A 2D affine transform (D2D_MATRIX_3X2_F): x' = m11 x + m21 y + dx,
/// y' = m12 x + m22 y + dy, kept as [m11, m12, m21, m22, dx, dy].
pub type Matrix = [f32; 6];

pub const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `a` then `b`.
pub fn then(a: &Matrix, b: &Matrix) -> Matrix {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

pub fn apply(m: &Matrix, x: f32, y: f32) -> (f32, f32) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

fn invert(m: &Matrix) -> Option<Matrix> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-12 {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    Some([a, b, c, d, -(m[4] * a + m[5] * c), -(m[4] * b + m[5] * d)])
}

/// A rectangle (left, top, right, bottom).
pub type Bounds = [f32; 4];

/// The bounds of `r` after `m`.
pub fn transform_bounds(m: &Matrix, r: &Bounds) -> Bounds {
    let corners = [apply(m, r[0], r[1]), apply(m, r[2], r[1]), apply(m, r[0], r[3]), apply(m, r[2], r[3])];
    let mut out = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for (x, y) in corners {
        out[0] = out[0].min(x);
        out[1] = out[1].min(y);
        out[2] = out[2].max(x);
        out[3] = out[3].max(y);
    }
    out
}

fn intersect(a: &Bounds, b: &Bounds) -> Bounds {
    [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]
}

/// A visual's clip.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Clip {
    #[default]
    None,
    /// SetClip(const D2D_RECT_F&).
    Rect(Bounds),
    /// SetClip(IDCompositionClip*): a rectangle clip object.
    Object(u32),
}

/// An IDCompositionVisual.
#[derive(Clone, Debug, PartialEq)]
pub struct Visual {
    pub offset: (f32, f32),
    pub transform: Matrix,
    pub clip: Clip,
    /// A swap chain (or 0).
    pub content: u32,
    /// Children, bottom first.
    pub children: Vec<u32>,
}

impl Default for Visual {
    fn default() -> Self {
        Self { offset: (0.0, 0.0), transform: IDENTITY, clip: Clip::None, content: 0, children: Vec::new() }
    }
}

impl Visual {
    /// Its space into its parent's.
    pub fn to_parent(&self) -> Matrix {
        let mut m = self.transform;
        m[4] += self.offset.0;
        m[5] += self.offset.1;
        m
    }

    /// AddVisual(visual, insertAbove, referenceVisual): with no reference,
    /// on top of the others (insertAbove FALSE) or below them all (TRUE);
    /// else just above or below the reference.
    pub fn add(&mut self, child: u32, above: bool, reference: u32) {
        self.children.retain(|&c| c != child);
        let at = self.children.iter().position(|&c| c == reference);
        let index = match (at, above) {
            (None, false) => self.children.len(),
            (None, true) => 0,
            (Some(i), true) => i + 1,
            (Some(i), false) => i,
        };
        self.children.insert(index, child);
    }
}

/// A side of a surface's tiles.
pub const TILE: u32 = 256;

/// A rectangle of whole pixels (left, top, right, bottom), as a RECT.
pub type Rect = [u32; 4];

/// The pixels of an IDCompositionSurface or IDCompositionVirtualSurface
/// (#235): ARGB words, kept in [`TILE`]-sized tiles so that a virtual
/// surface may be as large as DirectComposition allows (Firefox makes
/// them 1M x 1M and draws near the middle) while only what was drawn
/// takes memory. A pixel never drawn (or trimmed away) is transparent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    tiles: std::collections::BTreeMap<(u32, u32), Vec<u32>>,
}

impl Pixels {
    pub fn new(width: u32, height: u32) -> Self {
        Self { width, height, tiles: Default::default() }
    }

    /// The tiles that hold pixels.
    pub fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    /// `r` cut to the surface.
    fn clamp(&self, r: &Rect) -> Rect {
        [r[0].min(self.width), r[1].min(self.height), r[2].min(self.width), r[3].min(self.height)]
    }

    /// Put `src` (a `r`-sized picture, rows top first) at `r`; what is
    /// outside the surface is dropped.
    pub fn write(&mut self, r: &Rect, src: &[u32]) {
        let stride = r[2].saturating_sub(r[0]) as usize;
        let c = self.clamp(r);
        for y in c[1]..c[3] {
            let mut x = c[0];
            while x < c[2] {
                let (tx, ty) = (x / TILE, y / TILE);
                let end = ((tx + 1) * TILE).min(c[2]);
                let tile = self.tiles.entry((tx, ty)).or_insert_with(|| vec![0; (TILE * TILE) as usize]);
                let row = ((y % TILE) * TILE) as usize;
                let from = (y - r[1]) as usize * stride + (x - r[0]) as usize;
                let n = (end - x) as usize;
                if let Some(s) = src.get(from..from + n) {
                    tile[row + (x % TILE) as usize..row + (x % TILE) as usize + n].copy_from_slice(s);
                }
                x = end;
            }
        }
    }

    /// The pixels in `r` (transparent where nothing is), rows top first.
    pub fn read(&self, r: &Rect) -> Vec<u32> {
        let (w, h) = (r[2].saturating_sub(r[0]), r[3].saturating_sub(r[1]));
        let mut out = vec![0u32; w as usize * h as usize];
        let c = self.clamp(r);
        for y in c[1]..c[3] {
            let mut x = c[0];
            while x < c[2] {
                let (tx, ty) = (x / TILE, y / TILE);
                let end = ((tx + 1) * TILE).min(c[2]);
                if let Some(tile) = self.tiles.get(&(tx, ty)) {
                    let row = ((y % TILE) * TILE + x % TILE) as usize;
                    let to = (y - r[1]) as usize * w as usize + (x - r[0]) as usize;
                    let n = (end - x) as usize;
                    out[to..to + n].copy_from_slice(&tile[row..row + n]);
                }
                x = end;
            }
        }
        out
    }

    /// Keep only the pixels for which `keep(x, y)` holds; tiles left
    /// with nothing go.
    fn retain(&mut self, keep: impl Fn(u32, u32) -> bool) {
        self.tiles.retain(|&(tx, ty), tile| {
            let mut any = false;
            for (i, p) in tile.iter_mut().enumerate() {
                let (x, y) = (tx * TILE + i as u32 % TILE, ty * TILE + i as u32 / TILE);
                if !keep(x, y) {
                    *p = 0;
                } else if *p != 0 {
                    any = true;
                }
            }
            any
        });
    }

    /// IDCompositionVirtualSurface::Resize: pixels beyond the new size
    /// are discarded; those within it stay.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        self.retain(|x, y| x < width && y < height);
    }

    /// IDCompositionVirtualSurface::Trim: only the pixels inside one of
    /// `rects` stay (none: all go).
    pub fn trim(&mut self, rects: &[Rect]) {
        self.retain(|x, y| rects.iter().any(|r| x >= r[0] && x < r[2] && y >= r[1] && y < r[3]));
    }

    /// IDCompositionSurface::Scroll: the pixels of `scroll` (within
    /// `clip`) move by (dx, dy); what they leave keeps its pixels, what
    /// they land on outside `clip` does not change.
    pub fn scroll(&mut self, scroll: &Rect, clip: &Rect, dx: i32, dy: i32) {
        let src = self.read(scroll);
        let (w, h) = (scroll[2].saturating_sub(scroll[0]) as i64, scroll[3].saturating_sub(scroll[1]) as i64);
        let c = self.clamp(clip);
        for y in 0..h {
            for x in 0..w {
                let (tx, ty) = (scroll[0] as i64 + x + dx as i64, scroll[1] as i64 + y + dy as i64);
                if tx < c[0] as i64 || ty < c[1] as i64 || tx >= c[2] as i64 || ty >= c[3] as i64 {
                    continue;
                }
                let p = src[(y * w + x) as usize];
                self.write(&[tx as u32, ty as u32, tx as u32 + 1, ty as u32 + 1], &[p]);
            }
        }
    }

    /// The tiles as pictures: (left, top, width, height, pixels), each
    /// cut to the surface.
    pub fn pieces(&self) -> Vec<(u32, u32, u32, u32, Vec<u32>)> {
        let mut out = Vec::new();
        for (&(tx, ty), tile) in &self.tiles {
            let (x, y) = (tx * TILE, ty * TILE);
            let (w, h) = (TILE.min(self.width.saturating_sub(x)), TILE.min(self.height.saturating_sub(y)));
            if w == 0 || h == 0 {
                continue;
            }
            let pixels = if w == TILE {
                tile[..(TILE * h) as usize].to_vec()
            } else {
                tile.chunks_exact(TILE as usize).take(h as usize).flat_map(|row| row[..w as usize].iter().copied()).collect()
            };
            out.push((x, y, w, h, pixels));
        }
        out
    }
}

/// A visual's content: pictures in its own space, (left, top, width,
/// height, pixels, blend) each. A swap chain is one at (0, 0); a surface
/// is one per tile it holds.
pub type Content = Vec<(u32, u32, u32, u32, Vec<u32>, bool)>;

/// A picture placed in the target: its pixels (ARGB, premultiplied when
/// `blend`), the transform from its space to the target's, and the clip
/// in the target's space.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
    pub to_target: Matrix,
    pub clip: Bounds,
    /// Blend over what is below (premultiplied alpha); else copy.
    pub blend: bool,
}

/// The layers of `visual`'s tree, bottom first. `visual(va)` looks a
/// visual up, `clip_of(va)` a clip object's rectangle, `content(va)` a
/// swap chain's or a surface's pictures.
pub fn layers(
    root: u32,
    visual: &dyn Fn(u32) -> Option<Visual>,
    clip_of: &dyn Fn(u32) -> Option<Bounds>,
    content: &dyn Fn(u32) -> Option<Content>,
) -> Vec<Layer> {
    let mut out = Vec::new();
    let everything = [f32::MIN, f32::MIN, f32::MAX, f32::MAX];
    walk(root, &IDENTITY, &everything, visual, clip_of, content, &mut out, 0);
    out
}

#[allow(clippy::too_many_arguments)]
fn walk(
    va: u32,
    parent: &Matrix,
    parent_clip: &Bounds,
    visual: &dyn Fn(u32) -> Option<Visual>,
    clip_of: &dyn Fn(u32) -> Option<Bounds>,
    content: &dyn Fn(u32) -> Option<Content>,
    out: &mut Vec<Layer>,
    depth: usize,
) {
    let Some(v) = visual(va) else { return };
    if depth > 64 {
        return;
    }
    let m = then(&v.to_parent(), parent);
    let own = match v.clip {
        Clip::None => None,
        Clip::Rect(r) => Some(r),
        Clip::Object(o) => clip_of(o),
    };
    let clip = match own {
        Some(r) => intersect(parent_clip, &transform_bounds(&m, &r)),
        None => *parent_clip,
    };
    if clip[0] >= clip[2] || clip[1] >= clip[3] {
        return;
    }
    if v.content != 0 {
        for (x, y, width, height, pixels, blend) in content(v.content).unwrap_or_default() {
            let to_target = then(&[1.0, 0.0, 0.0, 1.0, x as f32, y as f32], &m);
            out.push(Layer { width, height, pixels, to_target, clip, blend });
        }
    }
    for child in &v.children {
        walk(*child, &m, &clip, visual, clip_of, content, out, depth + 1);
    }
}

/// Premultiplied `src` over `dst`.
fn over(src: u32, dst: u32) -> u32 {
    let a = src >> 24;
    if a == 255 {
        return src;
    }
    if a == 0 {
        return dst;
    }
    let inv = 255 - a;
    let mix = |shift: u32| {
        let s = (src >> shift) & 0xFF;
        let d = (dst >> shift) & 0xFF;
        ((s + (d * inv + 127) / 255).min(255)) << shift
    };
    mix(24) | mix(16) | mix(8) | mix(0)
}

/// Draw `layers` bottom first into a `width` x `height` picture (ARGB,
/// transparent black where nothing is). Each target pixel takes the
/// layer pixel under its centre (nearest).
/// Nothing for a window larger than a surface may be (its client size
/// is the window's, any i32, #351).
pub fn compose(width: u32, height: u32, layers: &[Layer]) -> Vec<u32> {
    if !crate::win32::gfx::surface_fits(width.min(i32::MAX as u32) as i32, height.min(i32::MAX as u32) as i32) {
        return Vec::new();
    }
    let mut out = vec![0u32; width as usize * height as usize];
    for layer in layers {
        let Some(back) = invert(&layer.to_target) else { continue };
        let area = intersect(&layer.clip, &transform_bounds(&layer.to_target, &[0.0, 0.0, layer.width as f32, layer.height as f32]));
        let x0 = area[0].max(0.0).floor() as i64;
        let y0 = area[1].max(0.0).floor() as i64;
        let x1 = (area[2].min(width as f32).ceil() as i64).min(width as i64);
        let y1 = (area[3].min(height as f32).ceil() as i64).min(height as i64);
        // Placed at whole pixels, unscaled (WebRender's layers and the
        // default swap chain): rows at a time.
        let m = &layer.to_target;
        if m[..4] == [1.0, 0.0, 0.0, 1.0] && m[4].fract() == 0.0 && m[5].fract() == 0.0 {
            let (tx, ty) = (m[4] as i64, m[5] as i64);
            let clip_x0 = layer.clip[0].max(0.0).ceil() as i64;
            let clip_y0 = layer.clip[1].max(0.0).ceil() as i64;
            let (x0, y0) = (x0.max(clip_x0).max(tx), y0.max(clip_y0).max(ty));
            let x1 = x1.min(layer.clip[2].min(width as f32).floor() as i64).min(tx + layer.width as i64);
            let y1 = y1.min(layer.clip[3].min(height as f32).floor() as i64).min(ty + layer.height as i64);
            for y in y0..y1 {
                let from = ((y - ty) as u32 * layer.width) as usize;
                for x in x0..x1 {
                    let Some(&src) = layer.pixels.get(from + (x - tx) as usize) else { break };
                    let at = (y as u32 * width + x as u32) as usize;
                    out[at] = if layer.blend { over(src, out[at]) } else { src | 0xFF00_0000 };
                }
            }
            continue;
        }
        for y in y0..y1 {
            let cy = y as f32 + 0.5;
            if cy < layer.clip[1] || cy >= layer.clip[3] {
                continue;
            }
            for x in x0..x1 {
                let cx = x as f32 + 0.5;
                if cx < layer.clip[0] || cx >= layer.clip[2] {
                    continue;
                }
                let (sx, sy) = apply(&back, cx, cy);
                if sx < 0.0 || sy < 0.0 {
                    continue;
                }
                let (sx, sy) = (sx as u32, sy as u32);
                if sx >= layer.width || sy >= layer.height {
                    continue;
                }
                let Some(&src) = layer.pixels.get((sy * layer.width + sx) as usize) else { continue };
                let at = (y as u32 * width + x as u32) as usize;
                out[at] = if layer.blend { over(src, out[at]) } else { src | 0xFF00_0000 };
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_child_goes_through_its_own_transform_then_its_offset_then_its_parents() {
        let parent = Visual { offset: (10.0, 0.0), ..Visual::default() };
        let child = Visual { offset: (0.0, 5.0), transform: [2.0, 0.0, 0.0, 2.0, 1.0, 1.0], ..Visual::default() };
        let m = then(&child.to_parent(), &parent.to_parent());
        assert_eq!(apply(&m, 3.0, 4.0), (17.0, 14.0));
    }

    #[test]
    fn add_visual_puts_a_child_where_direct_composition_does() {
        let mut v = Visual::default();
        // WebRender adds its layers back to front: (FALSE, NULL) each.
        v.add(1, false, 0);
        v.add(2, false, 0);
        v.add(3, true, 0);
        assert_eq!(v.children, [3, 1, 2]);
        v.add(4, true, 1);
        v.add(5, false, 1);
        assert_eq!(v.children, [3, 5, 1, 4, 2]);
        // Adding one again moves it.
        v.add(3, false, 0);
        assert_eq!(v.children, [5, 1, 4, 2, 3]);
    }

    fn solid(width: u32, height: u32, color: u32) -> Vec<u32> {
        vec![color; (width * height) as usize]
    }

    #[test]
    fn a_tree_of_two_swap_chains_composes_with_offset_scale_and_clip() {
        // The root shows a 4x4 red swap chain; a child at (2, 1), scaled
        // twice, shows a 1x1 half-transparent blue one, its clip cutting
        // its right half (the clip is in the child's own space).
        let visuals = |va: u32| -> Option<Visual> {
            match va {
                1 => Some(Visual { content: 10, children: vec![2], ..Visual::default() }),
                2 => Some(Visual {
                    offset: (2.0, 1.0),
                    transform: [2.0, 0.0, 0.0, 2.0, 0.0, 0.0],
                    clip: Clip::Object(30),
                    content: 20,
                    ..Visual::default()
                }),
                _ => None,
            }
        };
        let clips = |va: u32| (va == 30).then_some([0.0, 0.0, 0.5, 1.0]);
        let contents = |va: u32| match va {
            10 => Some(vec![(0, 0, 4, 4, solid(4, 4, 0xFFFF_0000), false)]),
            20 => Some(vec![(0, 0, 1, 1, vec![0x8000_0080], true)]),
            _ => None,
        };
        let list = layers(1, &visuals, &clips, &contents);
        assert_eq!(list.len(), 2);
        let out = compose(4, 4, &list);
        // #351: a window's client size of 64Ki x 64Ki is no picture, not
        // 16 GiB of one.
        assert!(compose(0x1_0000, 0x1_0000, &list).is_empty());
        let at = |x: u32, y: u32| out[(y * 4 + x) as usize];
        assert_eq!(at(0, 0), 0xFFFF_0000);
        // (2,1) and (2,2): blue over red; (3,1) is clipped off.
        assert_eq!(at(2, 1), 0xFF7F_0080);
        assert_eq!(at(2, 2), 0xFF7F_0080);
        assert_eq!(at(3, 1), 0xFFFF_0000);
        assert_eq!(at(1, 1), 0xFFFF_0000);
    }

    #[test]
    fn an_empty_clip_hides_a_visual_and_its_children() {
        let visuals = |va: u32| -> Option<Visual> {
            match va {
                1 => Some(Visual { clip: Clip::Rect([0.0, 0.0, 0.0, 0.0]), content: 10, children: vec![2], ..Visual::default() }),
                2 => Some(Visual { content: 10, ..Visual::default() }),
                _ => None,
            }
        };
        let contents = |_| Some(vec![(0, 0, 1, 1, vec![0xFFFF_FFFF], false)]);
        assert!(layers(1, &visuals, &|_| None, &contents).is_empty());
    }

    #[test]
    fn a_virtual_surface_takes_memory_only_where_it_was_drawn() {
        // Firefox's: 1M x 1M, its tiles drawn near (512K, 512K) (#235).
        let far = 512 * 1024 - 3;
        let mut s = Pixels::new(1 << 20, 1 << 20);
        let rect = [far, far + 2, far + 6, far + 4];
        let picture: Vec<u32> = (1..=12).collect();
        s.write(&rect, &picture);
        // Six by two pixels across a tile corner: four tiles.
        assert_eq!(s.tile_count(), 4);
        assert_eq!(s.read(&rect), picture);
        // Around them, nothing (transparent).
        assert_eq!(s.read(&[far - 1, far + 2, far + 1, far + 3]), [0, 1]);
        assert_eq!(s.read(&[0, 0, 2, 1]), [0, 0]);
        // Beyond its size: dropped on writing, transparent on reading.
        let mut small = Pixels::new(2, 2);
        small.write(&[1, 1, 3, 2], &[5, 6]);
        assert_eq!(small.read(&[0, 0, 3, 2]), [0, 0, 0, 0, 5, 0]);
    }

    #[test]
    fn resize_and_trim_discard_pixels_outside_what_stays() {
        let mut s = Pixels::new(600, 4);
        s.write(&[0, 0, 600, 1], &vec![7; 600]);
        assert_eq!(s.tile_count(), 3);
        // Trim to two rectangles: everything else goes, and tiles left
        // empty with it.
        s.trim(&[[0, 0, 2, 1], [10, 0, 11, 4]]);
        assert_eq!(s.read(&[0, 0, 12, 1]), [7, 7, 0, 0, 0, 0, 0, 0, 0, 0, 7, 0]);
        assert_eq!(s.tile_count(), 1);
        s.resize(1, 4);
        assert_eq!(s.read(&[0, 0, 12, 1]), [7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        // Growing again does not bring them back.
        s.resize(600, 4);
        assert_eq!(s.read(&[0, 0, 2, 1]), [7, 0]);
        s.trim(&[]);
        assert_eq!(s.tile_count(), 0);
    }

    #[test]
    fn scroll_moves_pixels_within_the_clip() {
        let mut s = Pixels::new(4, 1);
        s.write(&[0, 0, 4, 1], &[1, 2, 3, 4]);
        // The first three one right, clipped to the first three columns:
        // the third pixel's move is cut off; the first keeps its pixel.
        s.scroll(&[0, 0, 3, 1], &[0, 0, 3, 1], 1, 0);
        assert_eq!(s.read(&[0, 0, 4, 1]), [1, 1, 2, 4]);
    }

    #[test]
    fn a_surface_composes_tile_by_tile_where_its_visual_puts_it() {
        // A surface with a 2x1 picture at (300, 10), its visual moved back
        // by (299, 9): the picture lands at (1, 1).
        let mut s = Pixels::new(1024, 1024);
        s.write(&[300, 10, 302, 11], &[0xFFFF_0000, 0xFF00_FF00]);
        let pieces: Content = s.pieces().into_iter().map(|(x, y, w, h, p)| (x, y, w, h, p, true)).collect();
        assert_eq!(pieces.len(), 1);
        assert_eq!((pieces[0].0, pieces[0].1, pieces[0].2, pieces[0].3), (256, 0, 256, 256));
        let visuals = |va: u32| (va == 1).then(|| Visual { offset: (-299.0, -9.0), content: 10, ..Visual::default() });
        let list = layers(1, &visuals, &|_| None, &|_| Some(pieces.clone()));
        let out = compose(4, 3, &list);
        assert_eq!(&out[4..8], &[0, 0xFFFF_0000, 0xFF00_FF00, 0]);
        assert!(out[..4].iter().chain(&out[8..]).all(|p| *p == 0));
    }
}
