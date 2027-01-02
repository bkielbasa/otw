//! Client vertex arrays: a vertex read from the enabled arrays, their pointers, interleaved arrays and which draws take the modern path.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The vertex `index` of the enabled arrays (what they leave out, from
/// `current`).
fn array_vertex(memory: &mut dyn GuestMemory, current: GlVertex, client: &Client, index: u32) -> Option<GlVertex> {
    let mut v = current;
    let fetch = |memory: &mut dyn GuestMemory, array: &Array, normalize: bool| -> Vec<f32> {
        let size = if array.size == 0 || array.size == 0x80E1 { 4 } else { array.size };
        let stride = if array.stride != 0 { array.stride } else { size * type_size(array.kind) };
        read_values(memory, array.pointer + u64::from(index) * u64::from(stride), array.kind, size as usize, normalize)
    };
    if !client.vertex.enabled {
        return None;
    }
    let p = fetch(memory, &client.vertex, false);
    v.position = [p[0], p.get(1).copied().unwrap_or(0.0), p.get(2).copied().unwrap_or(0.0), p.get(3).copied().unwrap_or(1.0)];
    if client.color.enabled {
        let c = fetch(memory, &client.color, !matches!(client.color.kind, GL_FLOAT | GL_DOUBLE | 0x140B));
        v.color = [c[0], c[1], c[2], c.get(3).copied().unwrap_or(1.0)];
        if client.color.size == 4 && client.color.kind == 0x80E1 {
            v.color = [c[2], c[1], c[0], c[3]];
        }
    }
    if client.secondary_color.enabled {
        let c = fetch(memory, &client.secondary_color, !matches!(client.secondary_color.kind, GL_FLOAT | GL_DOUBLE | 0x140B));
        v.secondary = if client.secondary_color.size == 0x80E1 && client.secondary_color.kind == GL_UNSIGNED_BYTE {
            [c[2], c[1], c[0]]
        } else {
            [c[0], c.get(1).copied().unwrap_or(0.0), c.get(2).copied().unwrap_or(0.0)]
        };
    }
    if client.texcoord.enabled {
        let t = fetch(memory, &client.texcoord, false);
        v.texcoord = [t[0], t.get(1).copied().unwrap_or(0.0), t.get(2).copied().unwrap_or(0.0), t.get(3).copied().unwrap_or(1.0)];
    }
    for (slot, array) in v.multi.iter_mut().zip(&client.multi) {
        if array.enabled {
            let t = fetch(memory, array, false);
            *slot = [t[0], t.get(1).copied().unwrap_or(0.0), t.get(2).copied().unwrap_or(0.0), t.get(3).copied().unwrap_or(1.0)];
        }
    }
    if client.normal.enabled {
        let mut normal = client.normal;
        normal.size = 3;
        let n = fetch(memory, &normal, normal.kind != GL_FLOAT && normal.kind != GL_DOUBLE);
        v.normal = [n[0], n[1], n[2]];
    }
    if client.fog.enabled {
        let fog = Array { size: 1, kind: if client.fog.kind == 0 { GL_FLOAT } else { client.fog.kind }, ..client.fog };
        v.fog = fetch(memory, &fog, false)[0];
    }
    if client.edge.enabled {
        let edge = Array { size: 1, kind: GL_UNSIGNED_BYTE, ..client.edge };
        v.edge = fetch(memory, &edge, false)[0] != 0.0;
    }
    Some(v)
}

/// glGetPointerv's pointer `pname`: the arrays' and the selection and
/// feedback buffers'; None for another name.
pub(super) fn pointer_of(c: &Context, client: &Client, pname: u32) -> Option<u64> {
    Some(match pname {
        0x808E => client.vertex.pointer,   // GL_VERTEX_ARRAY_POINTER
        0x808F => client.normal.pointer,   // GL_NORMAL_ARRAY_POINTER
        0x8090 => client.color.pointer,    // GL_COLOR_ARRAY_POINTER
        0x8091 => 0,                       // GL_INDEX_ARRAY_POINTER
        0x8092 => match client.client_active {
            0 => client.texcoord.pointer,
            n => client.multi[(n as usize - 1).min(6)].pointer,
        }, // GL_TEXTURE_COORD_ARRAY_POINTER (the client-active unit's)
        0x8093 => client.edge.pointer,     // GL_EDGE_FLAG_ARRAY_POINTER
        0x0DF0 => c.picking.feedback_at,   // GL_FEEDBACK_BUFFER_POINTER
        0x0DF3 => c.picking.select_at,     // GL_SELECTION_BUFFER_POINTER
        0x8456 => client.fog.pointer,      // GL_FOG_COORD_ARRAY_POINTER
        0x845D => client.secondary_color.pointer, // GL_SECONDARY_COLOR_ARRAY_POINTER
        _ => return None,
    })
}

/// glInterleavedArrays: the arrays of a packed layout.
pub(super) fn interleaved(ctx: &ApiContext, thread: u32, format: u32, stride: u32, pointer: u64) {
    // (texcoord size, colour size and type, normal, vertex size, size in bytes)
    let (t, c, ckind, n, v, size) = match format {
        0x2A20 => (0, 0, 0, false, 2, 8),             // GL_V2F
        0x2A21 => (0, 0, 0, false, 3, 12),            // GL_V3F
        0x2A22 => (0, 4, GL_UNSIGNED_BYTE, false, 2, 12), // GL_C4UB_V2F
        0x2A23 => (0, 4, GL_UNSIGNED_BYTE, false, 3, 16), // GL_C4UB_V3F
        0x2A24 => (0, 3, GL_FLOAT, false, 3, 24),     // GL_C3F_V3F
        0x2A25 => (0, 0, 0, true, 3, 24),             // GL_N3F_V3F
        0x2A26 => (0, 4, GL_FLOAT, true, 3, 40),      // GL_C4F_N3F_V3F
        0x2A27 => (2, 0, 0, false, 3, 20),            // GL_T2F_V3F
        0x2A28 => (4, 0, 0, false, 4, 32),            // GL_T4F_V4F
        0x2A29 => (2, 4, GL_UNSIGNED_BYTE, false, 3, 24), // GL_T2F_C4UB_V3F
        0x2A2A => (2, 3, GL_FLOAT, false, 3, 32),     // GL_T2F_C3F_V3F
        0x2A2B => (2, 0, 0, true, 3, 32),             // GL_T2F_N3F_V3F
        0x2A2C => (2, 4, GL_FLOAT, true, 3, 48),      // GL_T2F_C4F_N3F_V3F
        0x2A2D => (4, 4, GL_FLOAT, true, 4, 60),      // GL_T4F_C4F_N3F_V4F
        _ => return,
    };
    let stride = if stride == 0 { size } else { stride };
    with_current(ctx, thread, |_, client| {
        let mut offset = 0u64;
        client.texcoord = Array { enabled: t > 0, size: t, kind: GL_FLOAT, stride, pointer: pointer + offset, buffer: 0 };
        offset += u64::from(t * 4);
        client.color = Array { enabled: c > 0, size: c, kind: ckind, stride, pointer: pointer + offset, buffer: 0 };
        offset += u64::from(if ckind == GL_UNSIGNED_BYTE { 4 } else { c * 4 });
        client.normal = Array { enabled: n, size: 3, kind: GL_FLOAT, stride, pointer: pointer + offset, buffer: 0 };
        offset += if n { 12 } else { 0 };
        client.vertex = Array { enabled: true, size: v, kind: GL_FLOAT, stride, pointer: pointer + offset, buffer: 0 };
        client.secondary_color.enabled = false;
        client.fog.enabled = false;
        client.edge.enabled = false;
    });
}

/// Draws that go through `modern::draw`: with a program in use or an
/// array or element buffer bound.
pub(super) fn modern_draw(ctx: &ApiContext, thread: u32) -> bool {
    with_current(ctx, thread, |c, client| {
        c.program_active()
            || super::super::modern::vao(c).element_buffer != 0
            || [client.vertex, client.color, client.secondary_color, client.texcoord, client.normal, client.fog, client.edge]
                .iter()
                .chain(&client.multi)
                .any(|a| a.enabled && a.buffer != 0)
    })
    .unwrap_or(false)
}

pub(super) fn with_current_vertices(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, indices: Vec<u32>) -> Vec<GlVertex> {
    let Some((current, client)) = with_current(ctx, thread, |c, client| {
        let arrays = Client {
            vertex: client.vertex,
            color: client.color,
            secondary_color: client.secondary_color,
            texcoord: client.texcoord,
            normal: client.normal,
            fog: client.fog,
            edge: client.edge,
            multi: client.multi,
            ..Client::default()
        };
        (c.current, arrays)
    }) else {
        return Vec::new();
    };
    indices.into_iter().filter_map(|i| array_vertex(memory, current, &client, i)).collect()
}
