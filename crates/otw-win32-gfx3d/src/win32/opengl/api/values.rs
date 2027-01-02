//! Values in guest memory: components read by their type, parameter vectors, matrices and evaluator maps read, and glGet's values written.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn type_size(kind: u32) -> u32 {
    match kind {
        GL_BYTE | GL_UNSIGNED_BYTE => 1,
        GL_SHORT | GL_UNSIGNED_SHORT | 0x140B => 2, // and GL_HALF_FLOAT
        GL_DOUBLE => 8,
        _ => 4,
    }
}

/// One component of `kind` at `at`; `normalize` maps integers to [0, 1]
/// or [-1, 1] (colours, normals).
/// (`at` whole, here and in the readers and writers below: a 64-bit
/// program's array may be above 4 GiB, #2226.)
pub(super) fn read_component(memory: &mut dyn GuestMemory, at: impl Into<u64>, kind: u32, normalize: bool) -> f32 {
    let bytes = memory.read_bytes_at(at.into(), type_size(kind) as usize).unwrap_or_default();
    let b = |i: usize| bytes.get(i).copied().unwrap_or(0);
    let (value, scale) = match kind {
        GL_BYTE => (b(0) as i8 as f32, 127.0),
        GL_UNSIGNED_BYTE => (b(0) as f32, 255.0),
        GL_SHORT => (i16::from_le_bytes([b(0), b(1)]) as f32, 32767.0),
        GL_UNSIGNED_SHORT => (u16::from_le_bytes([b(0), b(1)]) as f32, 65535.0),
        GL_INT => (i32::from_le_bytes([b(0), b(1), b(2), b(3)]) as f32, 2_147_483_647.0),
        GL_UNSIGNED_INT => (u32::from_le_bytes([b(0), b(1), b(2), b(3)]) as f32, 4_294_967_295.0),
        GL_DOUBLE => (f64::from_le_bytes([b(0), b(1), b(2), b(3), b(4), b(5), b(6), b(7)]) as f32, 1.0),
        0x140B => (super::super::objects::half(u16::from_le_bytes([b(0), b(1)])), 1.0), // GL_HALF_FLOAT
        _ => (f32::from_le_bytes([b(0), b(1), b(2), b(3)]), 1.0),
    };
    if normalize {
        value / scale
    } else {
        value
    }
}

/// The type a family function's name ends in.
pub(in crate::win32::opengl) fn suffix_kind(name: &str) -> u32 {
    let name = name.strip_suffix('v').unwrap_or(name);
    if name.ends_with("ub") {
        GL_UNSIGNED_BYTE
    } else if name.ends_with("us") {
        GL_UNSIGNED_SHORT
    } else if name.ends_with("ui") {
        GL_UNSIGNED_INT
    } else if name.ends_with('b') {
        GL_BYTE
    } else if name.ends_with('s') {
        GL_SHORT
    } else if name.ends_with('i') {
        GL_INT
    } else if name.ends_with('d') {
        GL_DOUBLE
    } else {
        GL_FLOAT
    }
}

/// An integer argument by value: only its type's bits count (a short is
/// pushed as 32 bits).
pub(super) fn int_value(value: u32, kind: u32) -> f32 {
    match kind {
        GL_BYTE => value as u8 as i8 as f32,
        GL_UNSIGNED_BYTE => (value & 0xFF) as f32,
        GL_SHORT => value as u16 as i16 as f32,
        GL_UNSIGNED_SHORT => (value & 0xFFFF) as f32,
        GL_UNSIGNED_INT => value as f32,
        _ => value as i32 as f32,
    }
}

/// Integer arguments of glColor/glNormal by value: normalized as their
/// type says.
pub(super) fn normalize_int(value: u32, kind: u32) -> f32 {
    match kind {
        GL_BYTE => value as u8 as i8 as f32 / 127.0,
        GL_UNSIGNED_BYTE => (value & 0xFF) as f32 / 255.0,
        GL_SHORT => value as u16 as i16 as f32 / 32767.0,
        GL_UNSIGNED_SHORT => (value & 0xFFFF) as f32 / 65535.0,
        GL_INT => value as i32 as f32 / 2_147_483_647.0,
        GL_UNSIGNED_INT => value as f32 / 4_294_967_295.0,
        _ => value as f32,
    }
}

/// A colour component as glGetIntegerv and glGetMaterialiv give it:
/// [-1, 1] mapped linearly onto the whole integer range.
pub(super) fn colour_to_int(v: f64) -> i32 {
    (v.clamp(-1.0, 1.0) * f64::from(i32::MAX)).round() as i32
}

/// How a glGet...v function gives its values: 'd' doubles, 'f' floats,
/// 'i' integers (by its name's ending).
pub(super) fn value_kind(name: &str) -> char {
    if name.ends_with("dv") {
        'd'
    } else if name.ends_with("fv") {
        'f'
    } else {
        'i'
    }
}

/// Values written at `out` as `kind` (`value_kind`) gives them: as
/// integers a colour (`colour`) maps [-1, 1] onto the whole range
/// (`colour_to_int`), anything else rounds to the nearest.
pub(in crate::win32::opengl) fn write_values(memory: &mut dyn GuestMemory, out: impl Into<u64>, values: &[f64], kind: char, colour: bool) {
    let out: u64 = out.into();
    for (i, v) in values.iter().enumerate() {
        let i = i as u64;
        let _ = match kind {
            'd' => memory.write_u64_at(out + i * 8, v.to_bits()),
            'f' => memory.write_u32_at(out + i * 4, (*v as f32).to_bits()),
            _ if colour => memory.write_u32_at(out + i * 4, colour_to_int(*v) as u32),
            _ => memory.write_u32_at(out + i * 4, v.round() as i32 as u32),
        };
    }
}

/// The glGet state that is a colour (glGetIntegerv maps it as one):
/// GL_CURRENT_COLOR, GL_LIGHT_MODEL_AMBIENT, GL_FOG_COLOR,
/// GL_ACCUM_CLEAR_VALUE, GL_COLOR_CLEAR_VALUE and GL_BLEND_COLOR.
pub(super) fn colour_state(pname: u32) -> bool {
    matches!(pname, 0x0B00 | 0x0B53 | 0x0B66 | 0x0B80 | 0x0C22 | 0x8005 | 0x8459)
}

/// glGetInteger64v's value for `pname`: what glGetIntegerv gives (the
/// first of its values), 0 for a state it has none of.
pub(in crate::win32::opengl) fn integer64(context: &Context, client: &Client, pname: u32) -> u64 {
    get_values(context, client, pname).and_then(|v| v.first().copied()).map_or(0, |v| v as i64 as u64)
}

/// GL queries' values (glGet*), as doubles.
pub(super) fn get_values(context: &Context, client: &Client, pname: u32) -> Option<Vec<f64>> {
    if let Some(values) = super::super::modern::get_values(context, pname) {
        return Some(values);
    }
    let b = |on: bool| vec![f64::from(u8::from(on))];
    let matrix = |m: &gl::Matrix| m.iter().map(|&v| v as f64).collect::<Vec<f64>>();
    Some(match pname {
        0x0BA2 => context.viewport.iter().map(|&v| v as f64).collect(), // GL_VIEWPORT
        0x0C10 => context.scissor.iter().map(|&v| v as f64).collect(), // GL_SCISSOR_BOX
        0x0D33 => vec![f64::from(super::super::proxy::MAX_TEXTURE_SIZE)],     // GL_MAX_TEXTURE_SIZE
        0x0D3A => vec![f64::from(super::super::proxy::MAX_RENDERBUFFER_SIZE); 2],                             // GL_MAX_VIEWPORT_DIMS
        0x0D31 => vec![8.0],                                           // GL_MAX_LIGHTS
        0x0D32 => vec![super::super::clip::MAX_CLIP_PLANES as f64],          // GL_MAX_CLIP_PLANES
        0x0D36 => vec![32.0],                                          // GL_MAX_MODELVIEW_STACK_DEPTH
        0x0D38 => vec![4.0],                                           // GL_MAX_PROJECTION_STACK_DEPTH
        0x0D39 => vec![4.0],                                           // GL_MAX_TEXTURE_STACK_DEPTH
        0x0D35 => vec![16.0],                                          // GL_MAX_ATTRIB_STACK_DEPTH
        0x0BB0 => vec![context.attrib_stack.len() as f64],                  // GL_ATTRIB_STACK_DEPTH
        0x0BB1 => vec![client.client_attribs.len() as f64],            // GL_CLIENT_ATTRIB_STACK_DEPTH
        0x0B31 => vec![64.0],                                          // GL_MAX_LIST_NESTING
        0x0D30 => vec![32.0],                                          // GL_MAX_EVAL_ORDER
        0x0DD0 => vec![f64::from(context.map_grid.one.1), f64::from(context.map_grid.one.2)], // GL_MAP1_GRID_DOMAIN
        0x0DD1 => vec![f64::from(context.map_grid.one.0)],             // GL_MAP1_GRID_SEGMENTS
        0x0DD2 => context.map_grid.two.iter().flat_map(|g| [f64::from(g.1), f64::from(g.2)]).collect(), // GL_MAP2_GRID_DOMAIN
        0x0DD3 => context.map_grid.two.iter().map(|g| f64::from(g.0)).collect(), // GL_MAP2_GRID_SEGMENTS
        0x84E1 => vec![f64::from(0x84C0 + client.client_active)],       // GL_CLIENT_ACTIVE_TEXTURE
        0x0D58..=0x0D5B => vec![16.0],                                 // GL_ACCUM_*_BITS
        0x0B80 => context.clear_accum.iter().map(|&v| v as f64).collect(), // GL_ACCUM_CLEAR_VALUE
        0x0B91 => vec![context.clear_stencil as f64],                  // GL_STENCIL_CLEAR_VALUE
        0x0B92 => vec![context.stencil_state.func[0] as f64],          // GL_STENCIL_FUNC
        0x0B93 => vec![context.stencil_state.value_mask[0] as f64],    // GL_STENCIL_VALUE_MASK
        0x0B94..=0x0B96 => vec![context.stencil_state.ops[0][(pname - 0x0B94) as usize] as f64],
        0x0B97 => vec![context.stencil_state.reference[0] as f64],     // GL_STENCIL_REF
        0x0B98 => vec![context.stencil_state.write_mask[0] as f64],    // GL_STENCIL_WRITEMASK
        0x8800 => vec![context.stencil_state.func[1] as f64],          // GL_STENCIL_BACK_FUNC
        0x8801..=0x8803 => vec![context.stencil_state.ops[1][(pname - 0x8801) as usize] as f64],
        0x8CA3 => vec![context.stencil_state.reference[1] as f64],     // GL_STENCIL_BACK_REF
        0x8CA4 => vec![context.stencil_state.value_mask[1] as f64],
        0x8CA5 => vec![context.stencil_state.write_mask[1] as f64],
        0x0B61..=0x0B66 | 0x8450 => context.fog.get(pname)?.iter().map(|&v| v as f64).collect(),
        0x0BF0 => vec![context.logic_op as f64],                       // GL_LOGIC_OP_MODE
        0x0B25 => vec![context.line_stipple.1 as f64],                 // GL_LINE_STIPPLE_PATTERN
        0x0B26 => vec![context.line_stipple.0 as f64],                 // GL_LINE_STIPPLE_REPEAT
        0x0D16 => vec![context.pixel_zoom.0 as f64],                   // GL_ZOOM_X
        0x0D17 => vec![context.pixel_zoom.1 as f64],                   // GL_ZOOM_Y
        0x0C01 => vec![context.window_draw_buffers.first().copied().unwrap_or(0) as f64], // GL_DRAW_BUFFER
        0x0C02 => vec![context.window_read_buffer as f64],             // GL_READ_BUFFER
        0x8068 => vec![context.bound_to(0x0DE0) as f64],               // GL_TEXTURE_BINDING_1D
        0x806A => vec![context.bound_to(0x806F) as f64],               // GL_TEXTURE_BINDING_3D
        0x8514 => vec![context.bound_to(0x8513) as f64],               // GL_TEXTURE_BINDING_CUBE_MAP
        0x84F6 => vec![context.bound_to(0x84F5) as f64],               // GL_TEXTURE_BINDING_RECTANGLE
        0x8C1C => vec![context.bound_to(0x8C18) as f64],               // GL_TEXTURE_BINDING_1D_ARRAY
        0x8C1D => vec![context.bound_to(0x8C1A) as f64],               // GL_TEXTURE_BINDING_2D_ARRAY
        0x8919 => vec![context.unit_samplers[context.active_texture as usize & 15] as f64], // GL_SAMPLER_BINDING
        0x8871 => vec![8.0],                                           // GL_MAX_TEXTURE_COORDS
        0x0D52..=0x0D55 => vec![8.0],                                  // GL_RED/GREEN/BLUE/ALPHA_BITS
        0x0D56 => vec![24.0],                                          // GL_DEPTH_BITS
        0x0D57 => vec![8.0],                                           // GL_STENCIL_BITS
        0x0C32 => b(!client.single_buffered),                          // GL_DOUBLEBUFFER
        0x0C33 => b(false),                                            // GL_STEREO
        0x0C31 => b(true),                                             // GL_RGBA_MODE
        0x0BA0 => vec![context.matrix_mode as f64],                    // GL_MATRIX_MODE
        0x0BA6 => matrix(context.modelview.last()?),                   // GL_MODELVIEW_MATRIX
        0x0BA7 => matrix(context.projection.last()?),                  // GL_PROJECTION_MATRIX
        0x0BA8 => matrix(context.texture_matrix.last()?),              // GL_TEXTURE_MATRIX
        0x0BA3 => vec![context.modelview.len() as f64],                // GL_MODELVIEW_STACK_DEPTH
        0x0BA4 => vec![context.projection.len() as f64],               // GL_PROJECTION_STACK_DEPTH
        0x0C22 => context.clear_color.iter().map(|&v| v as f64).collect(), // GL_COLOR_CLEAR_VALUE
        0x0B73 => vec![context.clear_depth as f64],                    // GL_DEPTH_CLEAR_VALUE
        0x0B72 => b(context.depth_mask),                               // GL_DEPTH_WRITEMASK
        0x0B70 => vec![context.depth_range.0 as f64, context.depth_range.1 as f64], // GL_DEPTH_RANGE
        0x0B00 => context.current.color.iter().map(|&v| v as f64).collect(), // GL_CURRENT_COLOR
        0x0B03 => {
            let t = if context.active_texture == 0 {
                context.current.texcoord
            } else {
                context.current.multi.get(context.active_texture as usize - 1).copied().unwrap_or(gl::NO_TEXCOORD)
            };
            t.iter().map(|&v| f64::from(v)).collect()
        } // GL_CURRENT_TEXTURE_COORDS
        0x0B07 => {
            let [x, y, z] = context.raster_pos.map_or([0.0; 3], |(p, _)| p);
            vec![f64::from(x), f64::from(y), f64::from(z), f64::from(context.raster_extra.1)]
        } // GL_CURRENT_RASTER_POSITION
        0x8453 => vec![f64::from(context.current.fog)], // GL_CURRENT_FOG_COORD
        0x8454 => vec![f64::from(if client.fog.kind == 0 { GL_FLOAT } else { client.fog.kind })], // GL_FOG_COORD_ARRAY_TYPE
        0x8455 => vec![f64::from(client.fog.stride)], // GL_FOG_COORD_ARRAY_STRIDE
        0x8457 => b(client.fog.enabled), // GL_FOG_COORD_ARRAY
        0x8459 => {
            let s = context.current.secondary;
            vec![f64::from(s[0]), f64::from(s[1]), f64::from(s[2]), 1.0]
        } // GL_CURRENT_SECONDARY_COLOR
        0x845A => vec![f64::from(if client.secondary_color.size == 0 { 3 } else { client.secondary_color.size })],
        0x845B => vec![f64::from(if client.secondary_color.kind == 0 { GL_FLOAT } else { client.secondary_color.kind })],
        0x845C => vec![f64::from(client.secondary_color.stride)],
        0x845E => b(client.secondary_color.enabled),
        0x8896 => vec![f64::from(client.vertex.buffer)],
        0x8897 => vec![f64::from(client.normal.buffer)],
        0x8898 => vec![f64::from(client.color.buffer)],
        0x889A => vec![f64::from(match client.client_active {
            0 => client.texcoord.buffer,
            n => client.multi[(n as usize - 1).min(6)].buffer,
        })],
        0x889B => vec![f64::from(client.edge.buffer)],
        0x889C => vec![f64::from(client.secondary_color.buffer)],
        0x889D => vec![f64::from(client.fog.buffer)],
        0x8069 => vec![context.bound_texture as f64],                  // GL_TEXTURE_BINDING_2D
        0x0CF0..=0x0CF5 | 0x0D00..=0x0D05 | 0x806B..=0x806E => {
            // GL_UNPACK_* and GL_PACK_*.
            let (unpack, name) = super::super::packing::store_mode(pname)?;
            vec![if unpack { client.unpack } else { client.pack }.get_pack(name)?]
        }
        0x0B11 => vec![context.point_size as f64],                     // GL_POINT_SIZE
        0x0B45 => vec![context.cull_mode as f64],                      // GL_CULL_FACE_MODE
        0x0B46 => vec![context.front_face as f64],                     // GL_FRONT_FACE
        0x0B52 => b(context.light_two_side),                           // GL_LIGHT_MODEL_TWO_SIDE
        0x0B53 => context.light_model_ambient.iter().map(|&v| f64::from(v)).collect(), // GL_LIGHT_MODEL_AMBIENT
        0x0B54 => vec![if context.shade_flat { 0x1D00 as f64 } else { 0x1D01 as f64 }], // GL_SHADE_MODEL
        0x0B32 => vec![context.list_base as f64],                     // GL_LIST_BASE
        0x0C40 => vec![context.picking.mode as f64],                   // GL_RENDER_MODE
        0x0CB0..=0x0CB9 => vec![context.pixel_maps.maps[(pname - 0x0CB0) as usize].len() as f64], // GL_PIXEL_MAP_*_SIZE
        0x0D34 => vec![super::super::pixels::MAX_PIXEL_MAP as f64],          // GL_MAX_PIXEL_MAP_TABLE
        0x0D10 => b(context.pixel_maps.map_color),                     // GL_MAP_COLOR
        0x0D11 => b(context.pixel_maps.map_stencil),                   // GL_MAP_STENCIL
        0x0D12 => vec![context.pixel_maps.index_shift as f64],         // GL_INDEX_SHIFT
        0x0D13 => vec![context.pixel_maps.index_offset as f64],        // GL_INDEX_OFFSET
        0x0D1E => vec![context.pixel_maps.depth_scale as f64],         // GL_DEPTH_SCALE
        0x0D1F => vec![context.pixel_maps.depth_bias as f64],          // GL_DEPTH_BIAS
        0x0D14 | 0x0D18 | 0x0D1A | 0x0D1C => vec![context.pixel_scale[[0x0D14, 0x0D18, 0x0D1A, 0x0D1C].iter().position(|&p| p == pname)?] as f64],
        0x0D15 | 0x0D19 | 0x0D1B | 0x0D1D => vec![context.pixel_bias[[0x0D15, 0x0D19, 0x0D1B, 0x0D1D].iter().position(|&p| p == pname)?] as f64],
        0x0D70 => vec![context.picking.names.len() as f64],            // GL_NAME_STACK_DEPTH
        0x0D37 => vec![super::super::select::MAX_NAMES as f64],               // GL_MAX_NAME_STACK_DEPTH
        0x0DF4 => vec![context.picking.select_size as f64],            // GL_SELECTION_BUFFER_SIZE
        0x0DF1 => vec![context.picking.feedback_size as f64],          // GL_FEEDBACK_BUFFER_SIZE
        0x0DF2 => vec![context.picking.feedback_type as f64],          // GL_FEEDBACK_BUFFER_TYPE
        0x0BE2 | 0x0B71 | 0x0B44 | 0x0B50 | 0x0DE1 | 0x0BC0 | 0x0C11 | 0x0B57 | 0x0BA1 | 0x0B90 | 0x0B60 | 0x0B24 | 0x0B42 | 0x0BF2
        | 0x0C60..=0x0C63 | 0x0DE0 | 0x806F | 0x8513 | 0x84F5 | 0x8458 | gl::GL_VERTEX_PROGRAM_POINT_SIZE | gl::GL_VERTEX_PROGRAM_TWO_SIDE => b(context.is_enabled(pname)),
        _ => return None,
    })
}

/// Read `count` values of `kind` at `at`.
pub(in crate::win32::opengl) fn read_values(memory: &mut dyn GuestMemory, at: impl Into<u64>, kind: u32, count: usize, normalize: bool) -> Vec<f32> {
    let at: u64 = at.into();
    let size = u64::from(type_size(kind));
    (0..count).map(|i| read_component(memory, at + i as u64 * size, kind, normalize)).collect()
}

pub(in crate::win32::opengl) fn matrix_at(memory: &mut dyn GuestMemory, at: impl Into<u64>, double: bool) -> gl::Matrix {
    let values = read_values(memory, at, if double { GL_DOUBLE } else { GL_FLOAT }, 16, false);
    let mut m = [0.0; 16];
    m.copy_from_slice(&values[..16]);
    m
}

/// Components a glLight/glMaterial/glTexEnv... parameter has.
pub(super) fn param_count(pname: u32) -> usize {
    match pname {
        gl::GL_AMBIENT | gl::GL_DIFFUSE | gl::GL_SPECULAR | gl::GL_POSITION | gl::GL_EMISSION
        | gl::GL_AMBIENT_AND_DIFFUSE | gl::GL_LIGHT_MODEL_AMBIENT | gl::GL_TEXTURE_ENV_COLOR
        | gl::GL_TEXTURE_BORDER_COLOR | 0x0B66 /* GL_FOG_COLOR */ | super::super::swizzle::GL_TEXTURE_SWIZZLE_RGBA => 4,
        gl::GL_SPOT_DIRECTION | gl::GL_COLOR_INDEXES => 3,
        _ => 1,
    }
}

pub(super) fn compare_index(c: crate::win32::raster::Compare) -> u32 {
    use crate::win32::raster::Compare::*;
    match c {
        Never => 0,
        Less => 1,
        Equal => 2,
        LessEqual => 3,
        Greater => 4,
        NotEqual => 5,
        GreaterEqual => 6,
        Always => 7,
    }
}

/// glMap1 / glMap2's map: `u` (and a 2D map's `v`) as (first, last,
/// stride, order), control points at `at` (doubles or floats), or the
/// error the arguments are.
pub(super) fn read_map(
    memory: &mut dyn GuestMemory,
    target: u32,
    u: (f64, f64, i32, i32),
    v: Option<(f64, f64, i32, i32)>,
    at: u64,
    double: bool,
) -> Result<super::super::fixed::EvalMap, u32> {
    use super::super::fixed::{map_components, map_is_2d, MAX_EVAL_ORDER};
    let k = map_components(target).filter(|_| map_is_2d(target) == v.is_some()).ok_or(gl::GL_INVALID_ENUM)?;
    let dims: Vec<(f64, f64, i32, i32)> = core::iter::once(u).chain(v).collect();
    if dims.iter().any(|&(first, last, stride, order)| first == last || stride < k as i32 || order < 1 || order > MAX_EVAL_ORDER as i32) {
        return Err(gl::GL_INVALID_VALUE);
    }
    let size = if double { 8 } else { 4 };
    let read = |memory: &mut dyn GuestMemory, index: u32| -> f64 {
        let at = at.wrapping_add(u64::from(index * size));
        if double {
            memory.read_u64_at(at).map_or(0.0, f64::from_bits)
        } else {
            memory.read_u32_at(at).map_or(0.0, |b| f64::from(f32::from_bits(b)))
        }
    };
    let (u_order, u_stride) = (u.3 as u32, u.2 as u32);
    let (v_order, v_stride) = v.map_or((1, 0), |v| (v.3 as u32, v.2 as u32));
    let mut points = Vec::with_capacity((u_order * v_order) as usize * k);
    for i in 0..u_order {
        for j in 0..v_order {
            for c in 0..k as u32 {
                points.push(read(memory, i * u_stride + j * v_stride + c));
            }
        }
    }
    Ok(super::super::fixed::EvalMap {
        domain: dims.iter().flat_map(|d| [d.0, d.1]).collect(),
        order: dims.iter().map(|d| d.3 as u32).collect(),
        points,
    })
}

/// A parameter vector (glLightfv...); integer colours are normalized.
pub(super) fn vector(memory: &mut dyn GuestMemory, at: impl Into<u64>, pname: u32, float: bool) -> [f32; 4] {
    let n = param_count(pname);
    let colour = n == 4 && pname != gl::GL_POSITION;
    let v = read_values(memory, at, if float { GL_FLOAT } else { GL_INT }, n, colour && !float);
    let mut out = [0.0; 4];
    out[..n].copy_from_slice(&v);
    out
}
