//! The vertex shader of a draw of many vertices run on the processors
//! (#2979): each part shades its own vertices, four at a time (`lanes`),
//! into its own share of one list of output registers. A vertex reads
//! nothing another writes, so each gets what it gets on one thread.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::Mutex;

use super::{lanes::VertexLanes, vertex_input, Bound, ShadedVertex, VertexSource};
use crate::platform::parallel;
use crate::win32::d3d11::dxbc::{self, Invocation};

/// The vertices of a part: tens to hundreds of microseconds of work.
const PART: usize = 256;
/// Draws of fewer vertices stay on one thread.
const WORTH_SPLITTING: usize = 4 * PART;

#[cfg(test)]
thread_local! {
    /// Tests: `Some(false)` shades on one thread only, `Some(true)` splits
    /// every draw of two vertices and more.
    pub(in crate::win32::opengl) static SPLIT: core::cell::Cell<Option<bool>> = const { core::cell::Cell::new(None) };
    /// Tests: the draws split.
    pub(in crate::win32::opengl) static DRAWS: core::cell::Cell<u32> = const { core::cell::Cell::new(0) };
}

/// The output registers of `vertices`, one vertex's after another's, each
/// `Invocation::outputs` long; None when the draw stays on one thread.
/// `lanes`: the draw's.
pub(super) fn outputs(shader: &dxbc::Shader, bound: &Bound, sources: &[(usize, VertexSource)], lanes: Option<&VertexLanes>, vertices: &[ShadedVertex]) -> Option<Vec<[u32; 4]>> {
    let lanes = lanes?;
    #[cfg(test)]
    let split = SPLIT.with(core::cell::Cell::get);
    #[cfg(not(test))]
    let split = None;
    if !split.unwrap_or_else(|| vertices.len() >= WORTH_SPLITTING && parallel::threads() > 1) {
        return None;
    }
    #[cfg(test)]
    DRAWS.with(|n| n.set(n.get() + 1));
    let per = if split.is_some() { 4 } else { PART };
    let registers = Invocation::new(shader).outputs.len();
    let mut out = vec![[0u32; 4]; registers * vertices.len()];
    {
        let parts: Vec<Mutex<(&[ShadedVertex], &mut [[u32; 4]])>> = vertices.chunks(per).zip(out.chunks_mut((registers * per).max(1))).map(Mutex::new).collect();
        parallel::run(parts.len(), &|i| {
            let mut part = parts[i].lock().unwrap_or_else(|p| p.into_inner());
            let (vertices, out) = &mut *part;
            shade(shader, bound, sources, lanes.clone(), vertices, out);
        });
    }
    Some(out)
}

/// One part: as `begin_program` shades a draw's vertices on one thread.
fn shade(shader: &dxbc::Shader, bound: &Bound, sources: &[(usize, VertexSource)], mut lanes: VertexLanes, vertices: &[ShadedVertex], out: &mut [[u32; 4]]) {
    let mut one: Option<Invocation> = None;
    let registers = out.len() / vertices.len().max(1);
    for (four, out) in vertices.chunks(4).zip(out.chunks_mut((4 * registers).max(1))) {
        if lanes.run(shader, bound, sources, four) {
            for (l, out) in out.chunks_mut(registers.max(1)).enumerate() {
                for (o, given) in out.iter_mut().zip(lanes.outputs(l)) {
                    *o = *given;
                }
            }
            continue;
        }
        let one = one.get_or_insert_with(|| Invocation::new(shader));
        for (v, out) in four.iter().zip(out.chunks_mut(registers.max(1))) {
            for (reg, source) in sources {
                if let Some(slot) = one.inputs.get_mut(*reg) {
                    *slot = vertex_input(v, *source);
                }
            }
            // (One that fails has zeros, as they are.)
            if dxbc::execute(shader, one, bound).is_ok() {
                out.copy_from_slice(&one.outputs);
            }
        }
    }
}
