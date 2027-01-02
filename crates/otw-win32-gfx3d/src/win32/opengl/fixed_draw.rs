//! What a draw takes out of its context past the colour and depth
//! buffers (`context::Target`): the fixed function's texture units with
//! their textures, and the per-fragment operations a plain draw leaves
//! out (`Extra`): the stencil buffer and test, fog, the logical
//! operation, the stipples, draw buffers past the first, float colour
//! buffers and the samples occlusion queries count.
//!
//! The fixed function's vertex values are laid out as: colour (0-3),
//! unit 0's coordinates (4-7), then, when fog, colour sum or more units
//! are on, the fog coordinate (8), the secondary colour (9-12) and
//! units 1-7's coordinates (13 on, four each).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::{
    context::*,
    fixed::{self, Fog, Stencil, TexUnit, UNITS},
    framebuffer::ExtraBuffer,
    shading::FragmentProgram,
    textures::Kind,
};
use crate::win32::raster;

/// Where the fog coordinate is among a vertex's values.
pub const FOG_VALUE: usize = 8;
/// Where the secondary colour is among a vertex's values.
pub const SECONDARY_VALUE: usize = 9;

/// Where unit `unit`'s texture coordinates are among a vertex's values.
pub fn texcoord_value(unit: usize) -> usize {
    if unit == 0 {
        4
    } else {
        13 + 4 * (unit - 1)
    }
}

/// How the fixed function's vertex stage lays out a draw's values.
pub struct Layout {
    pub units: Vec<TexUnit>,
    /// The fog coordinate and units past 0 are there.
    pub extended: bool,
}

impl Context {
    /// The layout of a draw's values: the units up to the last one
    /// enabled (at least `min_units`), and the fog coordinate when `fog`
    /// or fog is on.
    pub fn fixed_layout(&self, min_units: usize, fog: bool) -> Layout {
        let states: Vec<TexUnit> = (0..UNITS).map(|i| self.unit_state(i)).collect();
        let last = states.iter().rposition(|u| u.target().is_some()).map_or(0, |i| i + 1);
        let n = last.max(min_units).clamp(1, UNITS);
        let extended = fog || self.is_enabled(GL_FOG) || self.color_sum_enabled() || n > 1;
        let mut units = states;
        units.truncate(n);
        Layout { extended, units }
    }

    /// The vertex stage of the fixed function in `layout`.
    pub fn transform_vertex_in(&self, v: &GlVertex, layout: &Layout) -> raster::Vertex {
        let modelview = self.modelview.last().unwrap_or(&IDENTITY);
        let projection = self.projection.last().unwrap_or(&IDENTITY);
        let eye = transform(modelview, v.position);
        let clip = transform(projection, eye);
        let lighting = self.is_enabled(GL_LIGHTING);
        let generates = layout.units.iter().any(|u| u.caps[5..9].iter().any(|&on| on));
        let normal = if lighting || generates {
            let n = normal_matrix(modelview);
            let mut normal = [0.0; 3];
            for (row, slot) in normal.iter_mut().enumerate() {
                *slot = n[row][0] * v.normal[0] + n[row][1] * v.normal[1] + n[row][2] * v.normal[2];
            }
            normalize3(normal)
        } else {
            [0.0, 0.0, 1.0]
        };
        let color = if lighting { self.light(eye, normal, v.color) } else { v.color.map(|c| c.clamp(0.0, 1.0)) };
        let coords = |i: usize, unit: &TexUnit| -> [f32; 4] {
            let given = if i == 0 { v.texcoord } else { v.multi.get(i - 1).copied().unwrap_or(NO_TEXCOORD) };
            let t = unit.generate(given, v.position, eye, normal);
            transform(unit.matrix.last().unwrap_or(&IDENTITY), t)
        };
        let mut values = Vec::with_capacity(if layout.extended { 13 + 4 * layout.units.len() } else { 8 });
        values.extend_from_slice(&color);
        values.extend_from_slice(&layout.units.first().map_or(v.texcoord, |u| coords(0, u)));
        if layout.extended {
            let fog = if self.fog.source == fixed::GL_FOG_COORD {
                v.fog
            } else {
                let z = if eye[3] != 0.0 { eye[2] / eye[3] } else { eye[2] };
                z.abs()
            };
            values.push(fog);
            let sec = if lighting { [0.0; 3] } else { v.secondary.map(|c| c.clamp(0.0, 1.0)) };
            values.extend_from_slice(&[sec[0], sec[1], sec[2], 1.0]);
            for (i, unit) in layout.units.iter().enumerate().skip(1) {
                values.extend_from_slice(&coords(i, unit));
            }
        }
        // Two-sided lighting: the back face's colour last (`clip::
        // Extras::two_side`).
        if lighting && self.light_two_side {
            values.extend_from_slice(&self.light_face(false, eye, normal, v.color));
        }
        raster::Vertex::new(clip, values)
    }
}

/// One texture unit the fixed function textures with.
pub struct FixedUnit {
    pub unit: usize,
    pub name: u32,
    pub state: TexUnit,
}

/// The fixed function's texturing of a draw: its units and the
/// context's textures, taken for the draw.
pub struct FixedTexturing {
    pub units: Vec<FixedUnit>,
    pub textures: HashMap<u32, Texture>,
}

impl FixedTexturing {
    /// The units that texture, with the textures; None when none does.
    pub fn take(context: &mut Context) -> Option<FixedTexturing> {
        let mut units = Vec::new();
        for unit in 0..UNITS {
            let state = context.unit_state(unit);
            let Some(target) = state.target() else { continue };
            let name = context.bound_on(unit as u32, target);
            if !context.textures.get(&name).is_some_and(|t| t.width > 0 && t.height > 0) {
                continue;
            }
            units.push(FixedUnit { unit, name, state });
        }
        if units.is_empty() {
            return None;
        }
        let mut textures = core::mem::take(&mut context.textures);
        for u in &units {
            let sampler = context.unit_samplers[u.unit];
            if let (Some(params), Some(t)) = (context.objects.samplers.get(&sampler), textures.get_mut(&u.name)) {
                t.sampler_object = Some(*params);
            }
        }
        Some(FixedTexturing { units, textures })
    }

    pub fn finish(self, context: &mut Context) {
        let mut textures = self.textures;
        for t in textures.values_mut() {
            t.sampler_object = None;
        }
        textures.extend(core::mem::take(&mut context.textures));
        context.textures = textures;
    }

    /// A unit's coordinates in `values`, divided by q where the texture
    /// is not a cube map.
    fn coords(values: &[f32], unit: usize, kind: Kind) -> [f32; 4] {
        let at = texcoord_value(unit);
        let t: [f32; 4] = core::array::from_fn(|i| values.get(at + i).copied().unwrap_or(NO_TEXCOORD[i]));
        if kind == Kind::Cube {
            return t;
        }
        let q = if t[3] != 0.0 { t[3] } else { 1.0 };
        [t[0] / q, t[1] / q, t[2] / q, 1.0]
    }

    /// The colour after texturing `color` (the fragment's) through each
    /// unit.
    pub fn apply(&self, color: [f32; 4], f: &raster::Fragment, plane: Option<&raster::Plane>, flat: &[bool], scratch: &mut Vec<f32>) -> [f32; 4] {
        let mut texels = [[0.0f32; 4]; UNITS];
        for u in &self.units {
            let Some(t) = self.textures.get(&u.name) else { continue };
            let kind = t.kind();
            let coord = Self::coords(f.values, u.unit, kind);
            let lod = match plane.filter(|_| t.needs_lod()) {
                Some(plane) => {
                    plane.values_at(f.x + 1, f.y, flat, &[], f.values, scratch);
                    let right = Self::coords(scratch, u.unit, kind);
                    plane.values_at(f.x, f.y + 1, flat, &[], f.values, scratch);
                    let below = Self::coords(scratch, u.unit, kind);
                    let ddx = core::array::from_fn(|i| right[i] - coord[i]);
                    let ddy = core::array::from_fn(|i| below[i] - coord[i]);
                    Some(t.lod(ddx, ddy, coord) + u.state.lod_bias)
                }
                None => None,
            };
            texels[u.unit] = t.sample(coord, lod, None, [0; 3]);
        }
        let mut c = color;
        for u in &self.units {
            c = u.state.apply(texels[u.unit], c, color, &|n| texels.get(n).copied().unwrap_or([0.0; 4]));
        }
        c
    }
}

/// What a draw does past a plain one's colour and depth.
#[derive(Default)]
pub struct Extra {
    /// The stencil buffer (taken) and test, when the test is on.
    pub stencil: Option<(Vec<u8>, Stencil)>,
    /// Fog, when on (and the fixed function colours fragments).
    pub fog: Option<Fog>,
    /// GL_COLOR_SUM, when on without a fragment shader.
    pub color_sum: bool,
    pub logic_op: Option<u32>,
    pub polygon_stipple: Option<Vec<u32>>,
    pub line_stipple: Option<(u32, u16)>,
    /// Triangles are being drawn (the polygon stipple is for them).
    pub triangles: bool,
    /// The attachment each fragment output goes to (None: GL_NONE).
    pub routes: Vec<Option<usize>>,
    /// The colour attachments past 0 (taken).
    pub buffers: Vec<ExtraBuffer>,
    /// Attachment 0 as floats (taken).
    pub color_floats: Option<Vec<[f32; 4]>>,
    /// Fragments that passed (for occlusion queries).
    pub samples: u64,
}

impl Extra {
    /// What `context`'s state adds to a draw (`program`: a fragment
    /// shader colours fragments); None when nothing.
    pub fn take(context: &mut Context, program: bool) -> Option<Box<Extra>> {
        let mut e = Extra::default();
        let mut any = false;
        if context.is_enabled(fixed::GL_STENCIL_TEST) && context.has_stencil {
            context.ensure_stencil();
            e.stencil = Some((core::mem::take(&mut context.stencil), context.stencil_state));
            any = true;
        }
        if !program && context.is_enabled(GL_FOG) {
            e.fog = Some(context.fog);
            any = true;
        }
        if !program && context.color_sum_enabled() {
            e.color_sum = true;
            any = true;
        }
        if context.is_enabled(fixed::GL_COLOR_LOGIC_OP) {
            e.logic_op = Some(context.logic_op);
            any = true;
        }
        if context.is_enabled(fixed::GL_POLYGON_STIPPLE) {
            e.polygon_stipple = Some(context.polygon_stipple.clone());
            any = true;
        }
        if context.is_enabled(fixed::GL_LINE_STIPPLE) {
            e.line_stipple = Some(context.line_stipple);
            any = true;
        }
        e.routes = context.output_routes();
        if e.routes != [Some(0)] || !context.extra_color.is_empty() {
            e.buffers = core::mem::take(&mut context.extra_color);
            any = true;
        }
        if context.color_floats.is_some() {
            e.color_floats = context.color_floats.take();
            any = true;
        }
        if context.counts_samples() {
            any = true;
        }
        any.then(|| Box::new(e))
    }

    /// Put the buffers back (`same`: the context did not change size).
    pub fn finish(self: Box<Self>, context: &mut Context, same: bool) {
        let e = *self;
        if same {
            if let Some((stencil, _)) = e.stencil {
                context.stencil = stencil;
            }
            if !e.buffers.is_empty() {
                context.extra_color = e.buffers;
            }
            if e.color_floats.is_some() {
                context.color_floats = e.color_floats;
            }
        }
        context.count_samples(e.samples);
    }

    /// Whether window pixel (x, y from the bottom) is drawn at all (the
    /// polygon stipple).
    pub fn owns(&self, x: i32, y: i32) -> bool {
        match (&self.polygon_stipple, self.triangles) {
            (Some(rows), true) => fixed::polygon_stipple(rows, x, y),
            _ => true,
        }
    }

    /// Write a fragment's colour (`color` clamped, `raw` not) at `at`
    /// into each draw buffer: output n of `program` into the attachment
    /// draw buffer n names (the fixed function's colour into all).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn write(&mut self, at: usize, main: &mut [u32], color: [f32; 4], raw: [f32; 4], program: Option<&FragmentProgram>, blend: &raster::Blend, constant: [f32; 4]) {
        let routes = core::mem::take(&mut self.routes);
        for (output, route) in routes.iter().enumerate() {
            let Some(attachment) = *route else { continue };
            let raw = match program {
                Some(p) if output > 0 => p.output(output),
                _ => raw,
            };
            let color = if output == 0 || program.is_none() { color } else { raw.map(|c| c.clamp(0.0, 1.0)) };
            let logic = self.logic_op;
            let (bytes, floats): (&mut [u32], Option<&mut Vec<[f32; 4]>>) = if attachment == 0 {
                (main, self.color_floats.as_mut())
            } else {
                match self.buffers.iter_mut().find(|b| b.attachment == attachment) {
                    Some(b) => (&mut b.color[..], b.floats.as_mut()),
                    None => continue,
                }
            };
            // Dual-source blending draws into the first draw buffer alone.
            let second = super::context::dual::second(blend, program, raw);
            write_pixel(bytes, floats, at, [color, raw, second], logic, blend, constant);
        }
        self.routes = routes;
    }
}

#[allow(clippy::too_many_arguments)]
fn write_pixel(bytes: &mut [u32], floats: Option<&mut Vec<[f32; 4]>>, at: usize, [color, raw, second]: [[f32; 4]; 3], logic: Option<u32>, blend: &raster::Blend, constant: [f32; 4]) {
    if let Some(floats) = floats {
        let Some(dst) = floats.get(at).copied() else { return };
        let out = blend.apply_dual(raw, second, dst, constant);
        floats[at] = out;
        if let Some(b) = bytes.get_mut(at) {
            *b = raster::pack_argb(out);
        }
        return;
    }
    let Some(&dst) = bytes.get(at) else { return };
    let out = match logic {
        Some(op) => {
            let mask: u32 = [(0, 16), (1, 8), (2, 0), (3, 24)].iter().filter(|(c, _)| blend.write_mask & (1 << c) != 0).map(|(_, s)| 0xFFu32 << s).sum();
            let v = fixed::logic_op(op, raster::pack_argb(color), dst);
            (v & mask) | (dst & !mask)
        }
        None => raster::pack_argb(blend.apply_dual(color, second.map(|c| c.clamp(0.0, 1.0)), raster::unpack_argb(dst), constant)),
    };
    bytes[at] = out;
}
