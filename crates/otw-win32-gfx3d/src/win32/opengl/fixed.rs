//! The fixed function's per-unit texturing and its per-fragment
//! operations past the depth test and blending: texture units (each
//! with its environment, combiner, coordinate generation and matrix),
//! fog, the stencil test, logical operations and the stipples.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::{Matrix, IDENTITY};

/// Texture units the fixed function has (GL_MAX_TEXTURE_UNITS) and
/// coordinate sets a vertex carries.
pub const UNITS: usize = 8;

pub const GL_TEXTURE_GEN_S: u32 = 0x0C60;
pub const GL_STENCIL_TEST: u32 = 0x0B90;
pub const GL_LINE_STIPPLE: u32 = 0x0B24;
pub const GL_POLYGON_STIPPLE: u32 = 0x0B42;
pub const GL_COLOR_LOGIC_OP: u32 = 0x0BF2;
pub const GL_TEXTURE_1D: u32 = 0x0DE0;
pub const GL_TEXTURE_3D: u32 = 0x806F;
pub const GL_TEXTURE_CUBE_MAP: u32 = 0x8513;
pub const GL_TEXTURE_RECTANGLE: u32 = 0x84F5;

/// The capabilities glEnable turns on per texture unit.
pub const UNIT_CAPS: [u32; 9] = [
    GL_TEXTURE_1D,
    super::context::GL_TEXTURE_2D,
    GL_TEXTURE_3D,
    GL_TEXTURE_CUBE_MAP,
    GL_TEXTURE_RECTANGLE,
    GL_TEXTURE_GEN_S,
    GL_TEXTURE_GEN_S + 1,
    GL_TEXTURE_GEN_S + 2,
    GL_TEXTURE_GEN_S + 3,
];

/// glTexGen for one coordinate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TexGen {
    pub mode: u32,
    pub object_plane: [f32; 4],
    /// In eye coordinates (glTexGen transformed it by the inverse of the
    /// modelview matrix of the time).
    pub eye_plane: [f32; 4],
}

pub const GL_EYE_LINEAR: u32 = 0x2400;
pub const GL_OBJECT_LINEAR: u32 = 0x2401;
pub const GL_SPHERE_MAP: u32 = 0x2402;
pub const GL_NORMAL_MAP: u32 = 0x8511;
pub const GL_REFLECTION_MAP: u32 = 0x8512;

impl TexGen {
    fn defaults() -> [TexGen; 4] {
        let plane = |i: usize| core::array::from_fn(|k| if k == i && i < 2 { 1.0 } else { 0.0 });
        core::array::from_fn(|i| TexGen { mode: GL_EYE_LINEAR, object_plane: plane(i), eye_plane: plane(i) })
    }
}

/// GL_COMBINE's state (ARB_texture_env_combine).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Combine {
    pub rgb: u32,
    pub alpha: u32,
    pub source_rgb: [u32; 3],
    pub source_alpha: [u32; 3],
    pub operand_rgb: [u32; 3],
    pub operand_alpha: [u32; 3],
    pub rgb_scale: f32,
    pub alpha_scale: f32,
}

const GL_TEXTURE: u32 = 0x1702;
const GL_CONSTANT: u32 = 0x8576;
const GL_PRIMARY_COLOR: u32 = 0x8577;
const GL_PREVIOUS: u32 = 0x8578;
const GL_SRC_COLOR: u32 = 0x0300;
const GL_SRC_ALPHA: u32 = 0x0302;

impl Default for Combine {
    fn default() -> Self {
        Combine {
            rgb: 0x2100,
            alpha: 0x2100,
            source_rgb: [GL_TEXTURE, GL_PREVIOUS, GL_CONSTANT],
            source_alpha: [GL_TEXTURE, GL_PREVIOUS, GL_CONSTANT],
            operand_rgb: [GL_SRC_COLOR, GL_SRC_COLOR, GL_SRC_ALPHA],
            operand_alpha: [GL_SRC_ALPHA; 3],
            rgb_scale: 1.0,
            alpha_scale: 1.0,
        }
    }
}

impl Combine {
    /// glTexEnv of a combiner name; false when it is not one.
    pub fn set(&mut self, pname: u32, value: f32) -> bool {
        let v = value as u32;
        match pname {
            0x8571 => self.rgb = v,
            0x8572 => self.alpha = v,
            0x8580..=0x8582 => self.source_rgb[(pname - 0x8580) as usize] = v,
            0x8588..=0x858A => self.source_alpha[(pname - 0x8588) as usize] = v,
            0x8590..=0x8592 => self.operand_rgb[(pname - 0x8590) as usize] = v,
            0x8598..=0x859A => self.operand_alpha[(pname - 0x8598) as usize] = v,
            0x8573 => self.rgb_scale = value,
            0x0D1C => self.alpha_scale = value,
            _ => return false,
        }
        true
    }

    pub fn get(&self, pname: u32) -> Option<f32> {
        Some(match pname {
            0x8571 => self.rgb as f32,
            0x8572 => self.alpha as f32,
            0x8580..=0x8582 => self.source_rgb[(pname - 0x8580) as usize] as f32,
            0x8588..=0x858A => self.source_alpha[(pname - 0x8588) as usize] as f32,
            0x8590..=0x8592 => self.operand_rgb[(pname - 0x8590) as usize] as f32,
            0x8598..=0x859A => self.operand_alpha[(pname - 0x8598) as usize] as f32,
            0x8573 => self.rgb_scale,
            0x0D1C => self.alpha_scale,
            _ => return None,
        })
    }
}

/// A texture unit's fixed-function state, kept here while another unit
/// is the active one (the active unit's is the context's own fields).
#[derive(Clone, Debug, PartialEq)]
pub struct TexUnit {
    pub env_mode: u32,
    pub env_color: [f32; 4],
    pub combine: Combine,
    pub texgen: [TexGen; 4],
    pub matrix: Vec<Matrix>,
    /// `UNIT_CAPS` enabled.
    pub caps: [bool; 9],
    /// GL_TEXTURE_FILTER_CONTROL's GL_TEXTURE_LOD_BIAS.
    pub lod_bias: f32,
}

impl Default for TexUnit {
    fn default() -> Self {
        TexUnit {
            env_mode: super::context::GL_MODULATE,
            env_color: [0.0; 4],
            combine: Combine::default(),
            texgen: TexGen::defaults(),
            matrix: vec![IDENTITY],
            caps: [false; 9],
            lod_bias: 0.0,
        }
    }
}

impl TexUnit {
    /// The target it textures from: cube map, 3D, rectangle, 2D, 1D (the
    /// first enabled in that order); None when texturing is off.
    pub fn target(&self) -> Option<u32> {
        [(3, GL_TEXTURE_CUBE_MAP), (2, GL_TEXTURE_3D), (4, GL_TEXTURE_RECTANGLE), (1, super::context::GL_TEXTURE_2D), (0, GL_TEXTURE_1D)]
            .into_iter()
            .find(|(i, _)| self.caps[*i])
            .map(|(_, t)| t)
    }

    /// Generate the texture coordinates it generates for a vertex: its
    /// object and eye positions and eye normal; `t` keeps the others.
    pub fn generate(&self, t: [f32; 4], object: [f32; 4], eye: [f32; 4], normal: [f32; 3]) -> [f32; 4] {
        if !self.caps[5..9].iter().any(|&on| on) {
            return t;
        }
        let dot = |p: [f32; 4], v: [f32; 4]| p[0] * v[0] + p[1] * v[1] + p[2] * v[2] + p[3] * v[3];
        // The unit vector from the eye to the vertex, and its reflection.
        let e = if eye[3] != 0.0 { [eye[0] / eye[3], eye[1] / eye[3], eye[2] / eye[3]] } else { [eye[0], eye[1], eye[2]] };
        let len = (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt();
        let u = if len > 0.0 { [e[0] / len, e[1] / len, e[2] / len] } else { [0.0, 0.0, -1.0] };
        let nu = normal[0] * u[0] + normal[1] * u[1] + normal[2] * u[2];
        let r = [u[0] - 2.0 * normal[0] * nu, u[1] - 2.0 * normal[1] * nu, u[2] - 2.0 * normal[2] * nu];
        let m = 2.0 * (r[0] * r[0] + r[1] * r[1] + (r[2] + 1.0) * (r[2] + 1.0)).sqrt();
        let sphere = if m > 0.0 { [r[0] / m + 0.5, r[1] / m + 0.5] } else { [0.5, 0.5] };
        let mut out = t;
        for (i, g) in self.texgen.iter().enumerate() {
            if !self.caps[5 + i] {
                continue;
            }
            out[i] = match g.mode {
                GL_OBJECT_LINEAR => dot(g.object_plane, object),
                GL_SPHERE_MAP if i < 2 => sphere[i],
                GL_REFLECTION_MAP if i < 3 => r[i],
                GL_NORMAL_MAP if i < 3 => normal[i],
                GL_EYE_LINEAR => dot(g.eye_plane, eye),
                _ => out[i],
            };
        }
        out
    }

    /// The colour after this unit: its texel applied to `previous` (what
    /// the units before left) by the environment, `primary` the
    /// fragment's own colour, `others` the other units' texels (by unit,
    /// for GL_TEXTUREn sources).
    pub fn apply(&self, texel: [f32; 4], previous: [f32; 4], primary: [f32; 4], others: &dyn Fn(usize) -> [f32; 4]) -> [f32; 4] {
        let c = previous;
        let e = self.env_color;
        match self.env_mode {
            0x1E01 => texel, // GL_REPLACE
            0x2101 => {
                // GL_DECAL
                let a = texel[3];
                [c[0] * (1.0 - a) + texel[0] * a, c[1] * (1.0 - a) + texel[1] * a, c[2] * (1.0 - a) + texel[2] * a, c[3]]
            }
            0x0104 => [(c[0] + texel[0]).min(1.0), (c[1] + texel[1]).min(1.0), (c[2] + texel[2]).min(1.0), c[3] * texel[3]],
            0x0BE2 => [
                c[0] * (1.0 - texel[0]) + e[0] * texel[0],
                c[1] * (1.0 - texel[1]) + e[1] * texel[1],
                c[2] * (1.0 - texel[2]) + e[2] * texel[2],
                c[3] * texel[3],
            ],
            0x8570 => self.combine(texel, previous, primary, others), // GL_COMBINE
            _ => [c[0] * texel[0], c[1] * texel[1], c[2] * texel[2], c[3] * texel[3]],
        }
    }

    fn combine(&self, texel: [f32; 4], previous: [f32; 4], primary: [f32; 4], others: &dyn Fn(usize) -> [f32; 4]) -> [f32; 4] {
        let k = &self.combine;
        let source = |s: u32| -> [f32; 4] {
            match s {
                GL_TEXTURE => texel,
                GL_CONSTANT => self.env_color,
                GL_PRIMARY_COLOR => primary,
                GL_PREVIOUS => previous,
                s if (0x84C0..0x84C0 + UNITS as u32).contains(&s) => others((s - 0x84C0) as usize),
                _ => previous,
            }
        };
        let operand = |v: [f32; 4], op: u32| -> [f32; 3] {
            match op {
                0x0301 => [1.0 - v[0], 1.0 - v[1], 1.0 - v[2]],
                0x0302 => [v[3]; 3],
                0x0303 => [1.0 - v[3]; 3],
                _ => [v[0], v[1], v[2]],
            }
        };
        let alpha_operand = |v: [f32; 4], op: u32| if op == 0x0303 || op == 0x0301 { 1.0 - v[3] } else { v[3] };
        let a: [[f32; 3]; 3] = core::array::from_fn(|i| operand(source(k.source_rgb[i]), k.operand_rgb[i]));
        let al: [f32; 3] = core::array::from_fn(|i| alpha_operand(source(k.source_alpha[i]), k.operand_alpha[i]));
        let mix = |f: u32, x: [f32; 3], y: [f32; 3], z: [f32; 3]| -> [f32; 3] {
            core::array::from_fn(|i| match f {
                0x1E01 => x[i],
                0x0104 => x[i] + y[i],
                0x8574 => x[i] + y[i] - 0.5,
                0x8575 => x[i] * z[i] + y[i] * (1.0 - z[i]),
                0x84E7 => x[i] - y[i],
                _ => x[i] * y[i],
            })
        };
        let dot3 = matches!(k.rgb, 0x86AE | 0x86AF);
        let rgb = if dot3 {
            let d = 4.0 * ((a[0][0] - 0.5) * (a[1][0] - 0.5) + (a[0][1] - 0.5) * (a[1][1] - 0.5) + (a[0][2] - 0.5) * (a[1][2] - 0.5));
            [d; 3]
        } else {
            mix(k.rgb, a[0], a[1], a[2])
        };
        let alpha = if k.rgb == 0x86AF { rgb[0] } else { mix(k.alpha, [al[0]; 3], [al[1]; 3], [al[2]; 3])[0] };
        let s = k.rgb_scale;
        [(rgb[0] * s).clamp(0.0, 1.0), (rgb[1] * s).clamp(0.0, 1.0), (rgb[2] * s).clamp(0.0, 1.0), (alpha * k.alpha_scale).clamp(0.0, 1.0)]
    }
}

/// glFog's state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fog {
    pub mode: u32,
    pub density: f32,
    pub start: f32,
    pub end: f32,
    pub color: [f32; 4],
    /// GL_FOG_COORD_SRC: GL_FRAGMENT_DEPTH (eye distance) or GL_FOG_COORD.
    pub source: u32,
}

pub const GL_FOG_COORD: u32 = 0x8451;
pub const GL_COLOR_SUM: u32 = 0x8458;

impl Default for Fog {
    fn default() -> Self {
        Fog { mode: 0x0800, density: 1.0, start: 0.0, end: 1.0, color: [0.0; 4], source: 0x8452 }
    }
}

impl Fog {
    /// glFog*; false for a name it is not.
    pub fn set(&mut self, pname: u32, value: [f32; 4]) -> bool {
        match pname {
            0x0B65 => self.mode = value[0] as u32,
            0x0B62 => self.density = value[0],
            0x0B63 => self.start = value[0],
            0x0B64 => self.end = value[0],
            0x0B66 => self.color = value.map(|v| v.clamp(0.0, 1.0)),
            0x8450 => self.source = value[0] as u32,
            0x0B61 => {}
            _ => return false,
        }
        true
    }

    pub fn get(&self, pname: u32) -> Option<Vec<f32>> {
        Some(match pname {
            0x0B65 => vec![self.mode as f32],
            0x0B62 => vec![self.density],
            0x0B63 => vec![self.start],
            0x0B64 => vec![self.end],
            0x0B66 => self.color.to_vec(),
            0x8450 => vec![self.source as f32],
            0x0B61 => vec![0.0],
            _ => return None,
        })
    }

    /// How much of a fragment's colour stays at fog coordinate `c` (1:
    /// all, 0: only fog).
    pub fn factor(&self, c: f32) -> f32 {
        let c = c.abs();
        let f = match self.mode {
            0x2601 => {
                // GL_LINEAR
                if self.end == self.start {
                    1.0
                } else {
                    (self.end - c) / (self.end - self.start)
                }
            }
            0x0801 => (-(self.density * c) * (self.density * c)).exp(), // GL_EXP2
            _ => (-(self.density * c)).exp(),                          // GL_EXP
        };
        f.clamp(0.0, 1.0)
    }

    /// `color` fogged at coordinate `c` (alpha stays).
    pub fn apply(&self, color: [f32; 4], c: f32) -> [f32; 4] {
        let f = self.factor(c);
        [
            color[0] * f + self.color[0] * (1.0 - f),
            color[1] * f + self.color[1] * (1.0 - f),
            color[2] * f + self.color[2] * (1.0 - f),
            color[3],
        ]
    }
}

/// The stencil test's state, front faces first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stencil {
    pub func: [u32; 2],
    pub reference: [i32; 2],
    pub value_mask: [u32; 2],
    pub write_mask: [u32; 2],
    /// Stencil fail, depth fail, depth pass.
    pub ops: [[u32; 3]; 2],
}

const GL_KEEP: u32 = 0x1E00;

impl Default for Stencil {
    fn default() -> Self {
        Stencil { func: [0x0207; 2], reference: [0; 2], value_mask: [u32::MAX; 2], write_mask: [u32::MAX; 2], ops: [[GL_KEEP; 3]; 2] }
    }
}

/// Which faces a glStencil*Separate call is for.
pub fn faces(face: u32) -> &'static [usize] {
    match face {
        0x0404 => &[0],
        0x0405 => &[1],
        _ => &[0, 1],
    }
}

impl Stencil {
    /// The test for a fragment of `front` facing on `stored`.
    pub fn test(&self, front: bool, stored: u8) -> bool {
        let f = usize::from(!front);
        let mask = self.value_mask[f] & 0xFF;
        let reference = (self.reference[f].clamp(0, 255) as u32) & mask;
        let value = u32::from(stored) & mask;
        crate::win32::raster::Compare::from_index(self.func[f].wrapping_sub(0x200)).test(reference as f32, value as f32)
    }

    /// The new stored value after `which` (0 stencil fail, 1 depth fail,
    /// 2 pass) for a fragment of `front` facing.
    pub fn update(&self, front: bool, which: usize, stored: u8) -> u8 {
        let f = usize::from(!front);
        let reference = self.reference[f].clamp(0, 255) as u8;
        let new = match self.ops[f][which] {
            0 => 0,                         // GL_ZERO
            0x1E01 => reference,            // GL_REPLACE
            0x1E02 => stored.saturating_add(1), // GL_INCR
            0x1E03 => stored.saturating_sub(1), // GL_DECR
            0x150A => !stored,              // GL_INVERT
            0x8507 => stored.wrapping_add(1), // GL_INCR_WRAP
            0x8508 => stored.wrapping_sub(1), // GL_DECR_WRAP
            _ => stored,                    // GL_KEEP
        };
        let mask = (self.write_mask[f] & 0xFF) as u8;
        (stored & !mask) | (new & mask)
    }
}

/// glLogicOp's operation on a source and destination pixel.
pub fn logic_op(op: u32, s: u32, d: u32) -> u32 {
    match op {
        0x1500 => 0,
        0x1501 => s & d,
        0x1502 => s & !d,
        0x1504 => !s & d,
        0x1505 => d,
        0x1506 => s ^ d,
        0x1507 => s | d,
        0x1508 => !(s | d),
        0x1509 => !(s ^ d),
        0x150A => !d,
        0x150B => s | !d,
        0x150C => !s,
        0x150D => !s | d,
        0x150E => !(s & d),
        0x150F => u32::MAX,
        _ => s, // GL_COPY
    }
}

/// Whether a line stipple draws the `n`th pixel of a line.
pub fn line_stipple(factor: u32, pattern: u16, n: u32) -> bool {
    let bit = (n / factor.clamp(1, 256)) % 16;
    pattern & (1 << bit) != 0
}

/// Whether a polygon stipple (32 rows from the bottom, the most
/// significant bit leftmost) draws window pixel (x, y) from the bottom
/// left.
pub fn polygon_stipple(rows: &[u32], x: i32, y: i32) -> bool {
    let row = rows.get(y.rem_euclid(32) as usize).copied().unwrap_or(u32::MAX);
    row & (0x8000_0000 >> x.rem_euclid(32)) != 0
}

/// glGetMap's queries.
pub const GL_COEFF: u32 = 0x0A00;
pub const GL_ORDER: u32 = 0x0A01;
pub const GL_DOMAIN: u32 = 0x0A02;
/// GL_MAX_EVAL_ORDER.
pub const MAX_EVAL_ORDER: u32 = 32;

/// An evaluator map (glMap1, glMap2): its domain (u1, u2, then v1, v2
/// for a 2D map), order (u, then v) and control points packed as
/// glGetMap(GL_COEFF) gives them: `map_components` values each, a 2D
/// map's u by u and v fastest within each.
#[derive(Clone, Debug, PartialEq)]
pub struct EvalMap {
    pub domain: Vec<f64>,
    pub order: Vec<u32>,
    pub points: Vec<f64>,
}

/// The values each control point of map `target` has (GL_MAP1_* from
/// 0x0D90, GL_MAP2_* from 0x0DB0): None for a target there is not.
pub fn map_components(target: u32) -> Option<usize> {
    let index = match target {
        0x0D90..=0x0D98 => target - 0x0D90,
        0x0DB0..=0x0DB8 => target - 0x0DB0,
        _ => return None,
    };
    // COLOR_4, INDEX, NORMAL, TEXTURE_COORD_1..4, VERTEX_3, VERTEX_4.
    Some([4, 1, 3, 1, 2, 3, 4, 3, 4][index as usize])
}

/// Whether map `target` is a 2D one (GL_MAP2_*).
pub fn map_is_2d(target: u32) -> bool {
    (0x0DB0..=0x0DB8).contains(&target)
}

impl EvalMap {
    /// A map no glMap set: order 1, domain [0, 1], its one control point
    /// the attribute's initial value (white, index 1, normal (0, 0, 1),
    /// coordinates and vertices (0, 0, 0, 1) to their size).
    pub fn initial(target: u32) -> Option<EvalMap> {
        let n = map_components(target)?;
        let index = if map_is_2d(target) { target - 0x0DB0 } else { target - 0x0D90 };
        let points = match index {
            0 => vec![1.0; 4],
            1 => vec![1.0],
            2 => vec![0.0, 0.0, 1.0],
            _ => {
                let mut p = vec![0.0; n];
                if n == 4 {
                    p[3] = 1.0;
                }
                p
            }
        };
        let two = map_is_2d(target);
        Some(EvalMap {
            domain: if two { vec![0.0, 1.0, 0.0, 1.0] } else { vec![0.0, 1.0] },
            order: if two { vec![1, 1] } else { vec![1] },
            points,
        })
    }

    /// glGetMap's values for `query` (GL_COEFF, GL_ORDER, GL_DOMAIN).
    pub fn values(&self, query: u32) -> Option<Vec<f64>> {
        Some(match query {
            GL_COEFF => self.points.clone(),
            GL_ORDER => self.order.iter().map(|&o| f64::from(o)).collect(),
            GL_DOMAIN => self.domain.clone(),
            _ => return None,
        })
    }
}
