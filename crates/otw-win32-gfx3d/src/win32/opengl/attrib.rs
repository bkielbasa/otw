//! glPushAttrib and glPopAttrib (#243): the server attribute stack.
//!
//! glPushAttrib saves the context's state with the mask it was given;
//! glPopAttrib brings back only the groups that mask names (OpenGL 2.1
//! section 6.1.14 and its state tables), each group with its own enables
//! (GL_LINE_BIT: GL_LINE_SMOOTH and GL_LINE_STIPPLE...), GL_ENABLE_BIT
//! every enable. State that belongs to no group (the matrix stacks, the
//! buffers' contents, objects) is never touched; the one exception is
//! GL_TEXTURE_BIT, which keeps the parameters of the textures bound to
//! each unit's targets (#253). Both calls are commands: inside glNewList
//! they are compiled into the list (#252), unlike glPushClientAttrib.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::*;

pub const GL_CURRENT_BIT: u32 = 0x0000_0001;
pub const GL_POINT_BIT: u32 = 0x0000_0002;
pub const GL_LINE_BIT: u32 = 0x0000_0004;
pub const GL_POLYGON_BIT: u32 = 0x0000_0008;
pub const GL_POLYGON_STIPPLE_BIT: u32 = 0x0000_0010;
pub const GL_PIXEL_MODE_BIT: u32 = 0x0000_0020;
pub const GL_LIGHTING_BIT: u32 = 0x0000_0040;
pub const GL_FOG_BIT: u32 = 0x0000_0080;
pub const GL_VIEWPORT_BIT: u32 = 0x0000_0800;
pub const GL_TRANSFORM_BIT: u32 = 0x0000_1000;
pub const GL_ENABLE_BIT: u32 = 0x0000_2000;
pub const GL_HINT_BIT: u32 = 0x0000_8000;
pub const GL_EVAL_BIT: u32 = 0x0001_0000;
pub const GL_LIST_BIT: u32 = 0x0002_0000;
pub const GL_TEXTURE_BIT: u32 = 0x0004_0000;
pub const GL_SCISSOR_BIT: u32 = 0x0008_0000;
pub const GL_MULTISAMPLE_BIT: u32 = 0x2000_0000;
pub const GL_ALL_ATTRIB_BITS: u32 = 0xFFFF_FFFF;

/// glPushClientAttrib's groups.
pub const GL_CLIENT_PIXEL_STORE_BIT: u32 = 0x0000_0001;
pub const GL_CLIENT_VERTEX_ARRAY_BIT: u32 = 0x0000_0002;

/// GL_MAX_ATTRIB_STACK_DEPTH and GL_MAX_CLIENT_ATTRIB_STACK_DEPTH.
pub const MAX_ATTRIB_DEPTH: usize = 16;

/// The group (besides GL_ENABLE_BIT) an enable belongs to; 0: only
/// GL_ENABLE_BIT's. The texture units' enables (`fixed::UNIT_CAPS`) are
/// GL_TEXTURE_BIT's, handled with the units.
pub fn enable_group(cap: u32) -> u32 {
    match cap {
        0x0B10 | 0x8861 => GL_POINT_BIT, // GL_POINT_SMOOTH, GL_POINT_SPRITE
        0x0B20 | 0x0B24 => GL_LINE_BIT,  // GL_LINE_SMOOTH, GL_LINE_STIPPLE
        // GL_CULL_FACE, GL_POLYGON_SMOOTH, GL_POLYGON_STIPPLE, the
        // polygon offsets.
        0x0B44 | 0x0B41 | 0x0B42 | 0x8037 | 0x2A01 | 0x2A02 => GL_POLYGON_BIT,
        // GL_LIGHTING, GL_COLOR_MATERIAL, the lights.
        0x0B50 | 0x0B57 | 0x4000..=0x4007 => GL_LIGHTING_BIT,
        0x0B60 => GL_FOG_BIT,
        0x8458 => GL_LIGHTING_BIT | GL_FOG_BIT, // GL_COLOR_SUM
        0x0B71 => GL_DEPTH_BUFFER_BIT,
        0x0B90 => GL_STENCIL_BUFFER_BIT,
        // The clip planes, GL_NORMALIZE, GL_RESCALE_NORMAL.
        0x3000..=0x3007 | 0x0BA1 | 0x803A => GL_TRANSFORM_BIT,
        // GL_ALPHA_TEST, GL_BLEND, GL_DITHER, the logic ops.
        0x0BC0 | 0x0BE2 | 0x0BD0 | 0x0BF1 | 0x0BF2 => GL_COLOR_BUFFER_BIT,
        // The evaluator maps and GL_AUTO_NORMAL.
        0x0D80 | 0x0D90..=0x0D98 | 0x0DB0..=0x0DB8 => GL_EVAL_BIT,
        0x0C11 => GL_SCISSOR_BIT,
        GL_MULTISAMPLE | GL_SAMPLE_ALPHA_TO_COVERAGE | GL_SAMPLE_ALPHA_TO_ONE | GL_SAMPLE_COVERAGE
        | GL_SAMPLE_MASK => GL_MULTISAMPLE_BIT,
        _ => 0,
    }
}

/// One glPushAttrib: its mask, the state, and (GL_TEXTURE_BIT) the
/// parameters of the textures bound then.
#[derive(Clone, Debug)]
pub struct Pushed {
    mask: u32,
    state: Box<Context>,
    textures: Vec<(u32, TexParams)>,
}

/// A texture object's parameters (OpenGL 2.1's table 6.20, the texture
/// group): what GL_TEXTURE_BIT keeps of the bound textures. Not their
/// images.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TexParams {
    min_filter: u32,
    mag_filter: u32,
    wraps: [u32; 3],
    border: [f32; 4],
    priority: f32,
    lod: [f32; 3],
    levels: (u32, u32),
    compare: (u32, u32),
    auto_mipmap: bool,
    swizzle: super::swizzle::Swizzle,
}

impl TexParams {
    fn of(t: &Texture) -> Self {
        TexParams {
            min_filter: t.min_filter,
            mag_filter: t.mag_filter,
            wraps: [t.wrap_s, t.wrap_t, t.wrap_r],
            border: t.border,
            priority: t.priority,
            lod: t.lod,
            levels: (t.base_level, t.max_level),
            compare: (t.compare_mode, t.compare_func),
            auto_mipmap: t.auto_mipmap,
            swizzle: t.swizzle,
        }
    }

    fn put(&self, t: &mut Texture) {
        t.min_filter = self.min_filter;
        t.mag_filter = self.mag_filter;
        [t.wrap_s, t.wrap_t, t.wrap_r] = self.wraps;
        t.border = self.border;
        t.priority = self.priority;
        t.lod = self.lod;
        (t.base_level, t.max_level) = self.levels;
        (t.compare_mode, t.compare_func) = self.compare;
        t.auto_mipmap = self.auto_mipmap;
        t.swizzle = self.swizzle;
    }
}

impl Context {
    /// glPushAttrib(`mask`).
    pub fn push_attrib(&mut self, mask: u32) {
        if self.attrib_stack.len() >= MAX_ATTRIB_DEPTH {
            return self.set_error(GL_STACK_OVERFLOW);
        }
        let textures = if mask & GL_TEXTURE_BIT != 0 { self.bound_texture_params() } else { Vec::new() };
        let state = Box::new(self.attrib_copy());
        self.attrib_stack.push(Pushed { mask, state, textures });
    }

    /// glPopAttrib.
    pub fn pop_attrib(&mut self) {
        let Some(pushed) = self.attrib_stack.pop() else {
            return self.set_error(GL_STACK_UNDERFLOW);
        };
        // The textures' parameters go back into the objects bound at
        // the push, those still there (texture 0, the default one,
        // always is).
        for (name, params) in &pushed.textures {
            if *name == 0 {
                params.put(self.textures.entry(0).or_default());
            } else if let Some(texture) = self.textures.get_mut(name) {
                params.put(texture);
            }
        }
        self.restore(pushed.mask, *pushed.state);
    }

    /// The parameters of every texture bound to a unit's target, each
    /// texture once.
    fn bound_texture_params(&self) -> Vec<(u32, TexParams)> {
        let mut names: Vec<u32> = self.texture_units().into_iter().chain(self.bindings.values().copied()).collect();
        names.sort_unstable();
        names.dedup();
        let default = Texture::default();
        names
            .into_iter()
            .filter_map(|name| match self.textures.get(&name) {
                Some(t) => Some((name, TexParams::of(t))),
                None if name == 0 => Some((0, TexParams::of(&default))),
                None => None,
            })
            .collect()
    }

    /// What glPushAttrib keeps: the context without its buffers, display
    /// lists, textures and objects (they are not attributes).
    pub fn attrib_copy(&mut self) -> Context {
        let color = core::mem::take(&mut self.color);
        let depth = core::mem::take(&mut self.depth);
        let lists = core::mem::take(&mut self.lists);
        let textures = core::mem::take(&mut self.textures);
        let objects = core::mem::take(&mut self.objects);
        let stack = core::mem::take(&mut self.attrib_stack);
        let recording = self.recording.take();
        let window = self.window_framebuffer.take();
        let stencil = core::mem::take(&mut self.stencil);
        let window_stencil = self.window_stencil.take();
        let accum = core::mem::take(&mut self.accum);
        let extra = core::mem::take(&mut self.extra_color);
        let floats = self.color_floats.take();
        let samples = self.sample_buffers.take();
        let window_samples = self.window_samples_kept.take();
        let saved = self.clone();
        self.sample_buffers = samples;
        self.window_samples_kept = window_samples;
        self.stencil = stencil;
        self.window_stencil = window_stencil;
        self.accum = accum;
        self.extra_color = extra;
        self.color_floats = floats;
        self.color = color;
        self.depth = depth;
        self.lists = lists;
        self.textures = textures;
        self.objects = objects;
        self.attrib_stack = stack;
        self.recording = recording;
        self.window_framebuffer = window;
        saved
    }

    /// glPopAttrib of a state glPushAttrib(`mask`) saved: the groups
    /// `mask` names come back, the rest stays as it is now.
    pub fn restore(&mut self, mask: u32, mut saved: Context) {
        let has = |bit: u32| mask & bit != 0;
        if has(GL_CURRENT_BIT) {
            self.current = saved.current;
            self.raster_pos = saved.raster_pos;
            self.raster_extra = saved.raster_extra;
        }
        if has(GL_POINT_BIT) {
            self.point_size = saved.point_size;
        }
        if has(GL_LINE_BIT) {
            self.line_width = saved.line_width;
            self.line_stipple = saved.line_stipple;
        }
        if has(GL_POLYGON_BIT) {
            self.cull_mode = saved.cull_mode;
            self.front_face = saved.front_face;
            self.polygon_mode = saved.polygon_mode;
            self.polygon_offset = saved.polygon_offset;
        }
        if has(GL_POLYGON_STIPPLE_BIT) {
            self.polygon_stipple = core::mem::take(&mut saved.polygon_stipple);
        }
        if has(GL_PIXEL_MODE_BIT) {
            self.pixel_zoom = saved.pixel_zoom;
            self.pixel_scale = saved.pixel_scale;
            self.pixel_bias = saved.pixel_bias;
            self.pixel_maps = core::mem::take(&mut saved.pixel_maps);
            self.window_read_buffer = saved.window_read_buffer;
        }
        if has(GL_LIGHTING_BIT) {
            self.lights = saved.lights;
            self.material = saved.material;
            self.back_material = saved.back_material;
            self.light_two_side = saved.light_two_side;
            self.light_model_ambient = saved.light_model_ambient;
            self.color_material = saved.color_material;
            self.shade_flat = saved.shade_flat;
        }
        if has(GL_FOG_BIT) {
            self.fog = saved.fog;
        }
        if has(GL_DEPTH_BUFFER_BIT) {
            self.depth_func = saved.depth_func;
            self.depth_mask = saved.depth_mask;
            self.clear_depth = saved.clear_depth;
        }
        if has(GL_ACCUM_BUFFER_BIT) {
            self.clear_accum = saved.clear_accum;
        }
        if has(GL_STENCIL_BUFFER_BIT) {
            self.stencil_state = saved.stencil_state;
            self.clear_stencil = saved.clear_stencil;
        }
        if has(GL_VIEWPORT_BIT) {
            self.viewport = saved.viewport;
            self.depth_range = saved.depth_range;
        }
        if has(GL_TRANSFORM_BIT) {
            self.matrix_mode = saved.matrix_mode;
            self.clip_planes = saved.clip_planes;
        }
        if has(GL_COLOR_BUFFER_BIT) {
            self.blend = saved.blend;
            self.blend_color = saved.blend_color;
            self.alpha_func = saved.alpha_func;
            self.alpha_ref = saved.alpha_ref;
            self.clear_color = saved.clear_color;
            self.logic_op = saved.logic_op;
            self.window_draw_buffers = core::mem::take(&mut saved.window_draw_buffers);
        }
        if has(GL_LIST_BIT) {
            self.list_base = saved.list_base;
        }
        if has(GL_EVAL_BIT) {
            self.map_grid = saved.map_grid;
        }
        if has(GL_SCISSOR_BIT) {
            self.scissor = saved.scissor;
        }
        if has(GL_MULTISAMPLE_BIT) {
            self.sample_coverage = saved.sample_coverage;
            self.sample_mask = saved.sample_mask;
        }

        // The enables outside the texture units: GL_ENABLE_BIT's all,
        // a group's its own.
        let unit_caps = super::fixed::UNIT_CAPS;
        let mut caps: Vec<u32> = self.enabled.keys().chain(saved.enabled.keys()).copied().collect();
        caps.sort_unstable();
        caps.dedup();
        for cap in caps.into_iter().filter(|cap| !unit_caps.contains(cap)) {
            if has(GL_ENABLE_BIT) || has(enable_group(cap)) {
                match saved.enabled.get(&cap) {
                    Some(&on) => self.enabled.insert(cap, on),
                    None => self.enabled.remove(&cap),
                };
            }
        }

        // The texture units: every unit's state in `tex_units` (the
        // active one's lives in the context's own fields).
        if has(GL_TEXTURE_BIT) || has(GL_ENABLE_BIT) {
            self.save_unit();
            self.units[self.active_texture as usize] = self.bound_texture;
            saved.save_unit();
            saved.units[saved.active_texture as usize] = saved.bound_texture;
            if has(GL_TEXTURE_BIT) {
                // The texture matrix stacks are no attribute: each unit
                // keeps its own.
                for (unit, was) in self.tex_units.iter_mut().zip(saved.tex_units.iter()) {
                    let matrix = core::mem::take(&mut unit.matrix);
                    *unit = super::fixed::TexUnit { matrix, ..was.clone() };
                }
                self.units = saved.units;
                self.active_texture = saved.active_texture;
                self.bindings = core::mem::take(&mut saved.bindings);
                // A texture deleted since the push isn't bound again: its
                // name is not revived (the binding is the default, 0).
                let textures = &self.textures;
                for unit in self.units.iter_mut().filter(|n| **n != 0 && !textures.contains_key(&**n)) {
                    *unit = 0;
                }
                self.bindings.retain(|_, n| textures.contains_key(&*n));
            } else {
                for (unit, was) in self.tex_units.iter_mut().zip(saved.tex_units.iter()) {
                    unit.caps = was.caps;
                }
            }
            self.bound_texture = self.units[self.active_texture as usize];
            self.load_unit();
        }

        // The enables' copies elsewhere follow the table.
        self.blend.enabled = self.is_enabled(GL_BLEND);
        for (i, light) in self.lights.iter_mut().enumerate() {
            light.enabled = self.enabled.get(&(GL_LIGHT0 + i as u32)).copied().unwrap_or(false);
        }
    }
}
