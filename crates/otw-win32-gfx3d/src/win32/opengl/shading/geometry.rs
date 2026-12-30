//! The geometry stage of a draw with a program (OpenGL 3.2, #2962): the
//! vertex stage's vertices assembled into the primitives the geometry
//! shader takes, the shader run once for each, and what it emits (strips,
//! each ended by EndPrimitive) taken apart into a list of points, lines
//! or triangles the rest of the draw goes on with.

#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::{context::*, glsl::{StageCode, Type}};
use crate::win32::{
    d3d11::dxbc::{self, Bindings, Invocation},
    raster::Vertex,
};

pub(in super::super) const GL_LINES_ADJACENCY: u32 = 0x000A;
pub(in super::super) const GL_LINE_STRIP_ADJACENCY: u32 = 0x000B;
pub(in super::super) const GL_TRIANGLES_ADJACENCY: u32 = 0x000C;

/// The primitives of `n` vertices drawn as `mode`, as a geometry shader
/// that takes primitives of `per` vertices reads them: the vertices of
/// each, in order. Nothing when the mode is not one of that primitive
/// (GL_INVALID_OPERATION on a real driver).
pub(in super::super) fn primitives(mode: u32, per: usize, n: usize) -> Vec<Vec<usize>> {
    match (per, mode) {
        (1, GL_POINTS) => (0..n).map(|i| vec![i]).collect(),
        (2, GL_LINES) => (0..n / 2).map(|i| vec![2 * i, 2 * i + 1]).collect(),
        (2, GL_LINE_STRIP) => (1..n).map(|i| vec![i - 1, i]).collect(),
        (2, GL_LINE_LOOP) => {
            let mut lines: Vec<Vec<usize>> = (1..n).map(|i| vec![i - 1, i]).collect();
            if n > 1 {
                lines.push(vec![n - 1, 0]);
            }
            lines
        }
        (3, GL_TRIANGLES) => (0..n / 3).map(|i| vec![3 * i, 3 * i + 1, 3 * i + 2]).collect(),
        // Every other triangle of a strip swapped to keep the winding.
        (3, GL_TRIANGLE_STRIP) => (2..n).map(|i| if i % 2 == 0 { vec![i - 2, i - 1, i] } else { vec![i - 1, i - 2, i] }).collect(),
        (3, GL_TRIANGLE_FAN) => (2..n).map(|i| vec![0, i - 1, i]).collect(),
        (4, GL_LINES_ADJACENCY) => (0..n / 4).map(|i| (4 * i..4 * i + 4).collect()).collect(),
        (4, GL_LINE_STRIP_ADJACENCY) => (3..n).map(|i| (i - 3..=i).collect()).collect(),
        (6, GL_TRIANGLES_ADJACENCY) => (0..n / 6).map(|i| (6 * i..6 * i + 6).collect()).collect(),
        _ => Vec::new(),
    }
}

/// A strip of `n` emitted vertices from `first`, of output topology
/// `topology` (1 points, 3 a line strip, 5 a triangle strip), as the
/// vertices of a list: points, pairs or triples. A strip's odd triangles
/// are turned to keep the winding, the provoking vertex (the first or the
/// last, `provoking_first`) kept where the list has it.
pub(in super::super) fn strip_list(topology: u32, first: usize, n: usize, provoking_first: bool, out: &mut Vec<usize>) {
    match topology {
        1 => out.extend(first..first + n),
        3 => out.extend((1..n).flat_map(|i| [first + i - 1, first + i])),
        _ => {
            for i in 2..n {
                let (a, b, c) = (first + i - 2, first + i - 1, first + i);
                out.extend(match (i % 2 == 0, provoking_first) {
                    (true, _) => [a, b, c],
                    (false, false) => [b, a, c],
                    (false, true) => [a, c, b],
                });
            }
        }
    }
}

/// The mode of the list [`strip_list`] makes.
pub(in super::super) fn list_mode(topology: u32) -> u32 {
    match topology {
        1 => GL_POINTS,
        3 => GL_LINES,
        _ => GL_TRIANGLES,
    }
}

/// Run geometry shader `gs` over the vertices `vertices` of vertex shader
/// `vs` (their values: its output registers, four each) drawn as `mode`:
/// the mode and vertices the draw goes on with, the values of each the
/// geometry shader's output registers.
pub(in super::super) fn run(gs: &StageCode, vs: &StageCode, mode: u32, vertices: &[Vertex], bound: &dyn Bindings, provoking_first: bool) -> (u32, Vec<Vertex>) {
    let shader = &gs.shader;
    let topology = shader.output_topology();
    let per = shader.input_vertices();
    // Where each input register of a vertex comes from: an offset into
    // the vertex's values, or a constant (gl_PointSize unset: 1).
    let mut links: Vec<(usize, usize, Option<usize>)> = Vec::new();
    let output = |name: &str| vs.outputs.iter().find(|o| o.name == name);
    for input in &gs.inputs {
        let Type::Array(element, _) = &input.ty else { continue };
        let regs = element.regs() as usize;
        let base = input.reg as usize;
        if input.name == "gl_in" {
            // gl_Position, gl_PointSize, gl_ClipDistance[8].
            links.push((base, regs, Some(0)));
            links.push((base + 1, regs, output("gl_PointSize").map(|o| o.reg as usize * 4)));
            for d in 0..8 {
                links.push((base + 2 + d, regs, output("gl_ClipDistance").map(|o| (o.reg as usize + d) * 4)));
            }
            continue;
        }
        for r in 0..regs {
            links.push((base + r, regs, output(&input.name).filter(|o| r < o.ty.regs() as usize).map(|o| (o.reg as usize + r) * 4)));
        }
    }
    let mut inv = Invocation::new(shader);
    let mut emitted: Vec<Vertex> = Vec::new();
    let mut list: Vec<usize> = Vec::new();
    for (id, primitive) in primitives(mode, per, vertices.len()).iter().enumerate() {
        for slot in inv.inputs.iter_mut() {
            *slot = [0; 4];
        }
        for (k, &index) in primitive.iter().enumerate() {
            let values = &vertices[index].values;
            for &(reg, stride, from) in &links {
                let Some(slot) = inv.inputs.get_mut(reg + k * stride) else { continue };
                *slot = match from {
                    Some(at) => core::array::from_fn(|c| values.get(at + c).copied().unwrap_or(0.0).to_bits()),
                    None => [1.0f32.to_bits(), 0, 0, 0],
                };
            }
        }
        inv.primitive_id = id as u32;
        if dxbc::execute(shader, &mut inv, bound).is_err() {
            inv.emitted.clear();
            inv.streams.clear();
            continue;
        }
        let mut first = emitted.len();
        for item in inv.emitted.drain(..) {
            match item {
                Some(outputs) => {
                    let position = outputs.first().copied().unwrap_or([0; 4]).map(f32::from_bits);
                    emitted.push(Vertex::new(position, outputs.iter().flat_map(|o| o.map(f32::from_bits)).collect()));
                }
                None => {
                    strip_list(topology, first, emitted.len() - first, provoking_first, &mut list);
                    first = emitted.len();
                }
            }
        }
        inv.streams.clear();
        strip_list(topology, first, emitted.len() - first, provoking_first, &mut list);
    }
    (list_mode(topology), list.into_iter().map(|i| emitted[i].clone()).collect())
}
