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
/// swap chain's picture (width, height, pixels, blend).
pub fn layers(
    root: u32,
    visual: &dyn Fn(u32) -> Option<Visual>,
    clip_of: &dyn Fn(u32) -> Option<Bounds>,
    content: &dyn Fn(u32) -> Option<(u32, u32, Vec<u32>, bool)>,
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
    content: &dyn Fn(u32) -> Option<(u32, u32, Vec<u32>, bool)>,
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
        if let Some((width, height, pixels, blend)) = content(v.content) {
            out.push(Layer { width, height, pixels, to_target: m, clip, blend });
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
            10 => Some((4, 4, solid(4, 4, 0xFFFF_0000), false)),
            20 => Some((1, 1, vec![0x8000_0080], true)),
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
        let contents = |_| Some((1, 1, vec![0xFFFF_FFFF], false));
        assert!(layers(1, &visuals, &|_| None, &contents).is_empty());
    }
}
