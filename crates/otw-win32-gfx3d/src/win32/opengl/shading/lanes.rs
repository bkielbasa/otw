//! The vertex stage four vertices at a time (#2202): a vertex shader reads
//! only its own vertex, so the quad interpreter's four lanes
//! (`dxbc::execute_quad`) run four vertices as well as a quad's pixels, by
//! the draw's straight run when its uniforms decide the flow
//! (`dxbc::Straight`). What each vertex gets is what a run of its own
//! gives it, bit for bit; vertices this does not run (`run` says no) go
//! through the interpreter one by one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{quads_on, straight_runs, vertex_input, Bound, ShadedVertex, VertexSource};
use crate::win32::d3d11::dxbc::{self, Lanes4, Quad, Straight};

/// A draw of fewer vertices is not worth a straight run's recording.
const WORTH_RECORDING: usize = 24;

#[cfg(test)]
thread_local! {
    /// Tests: the vertices shaded four at a time.
    pub(in crate::win32::opengl) static VERTICES: core::cell::Cell<u32> = const { core::cell::Cell::new(0) };
}

/// The registers of four vertices at once, for one draw (a copy for each
/// part of one shaded on several processors, `many`).
#[derive(Clone)]
pub(super) struct VertexLanes {
    quad: Quad,
    straight: Option<Straight>,
}

impl VertexLanes {
    /// For a draw of `count` vertices with `shader`; None when it runs
    /// them one by one.
    pub(super) fn of(shader: &dxbc::Shader, bound: &Bound, count: usize) -> Option<VertexLanes> {
        if count < 2 || !shader.runs_quads() || !quads_on() {
            return None;
        }
        let straight = if count >= WORTH_RECORDING && straight_runs() { Straight::of(shader, bound) } else { None };
        Some(VertexLanes { quad: Quad::new(shader), straight })
    }

    /// Shade `vertices` (four at most): whether each has its outputs in
    /// its lane now. (A run that fails fails for all four: they are then
    /// run one by one, where only the vertices at fault do.)
    pub(super) fn run(&mut self, shader: &dxbc::Shader, bound: &Bound, sources: &[(usize, VertexSource)], vertices: &[ShadedVertex]) -> bool {
        let mut pixels = 0;
        for (l, v) in vertices.iter().take(4).enumerate() {
            pixels |= 1 << l;
            for (reg, source) in sources {
                if let Some(slot) = self.quad.inputs[l].get_mut(*reg) {
                    *slot = vertex_input(v, *source);
                }
            }
        }
        let lanes = Lanes4 { pixels, derivatives: false };
        let ran = match &self.straight {
            Some(straight) => dxbc::execute_straight(shader, straight, &mut self.quad, bound, lanes),
            None => dxbc::execute_quad(shader, &mut self.quad, bound, lanes),
        };
        #[cfg(test)]
        if ran.is_ok() {
            VERTICES.with(|n| n.set(n.get() + pixels.count_ones()));
        }
        ran.is_ok()
    }

    /// Vertex `l`'s output registers, of the last `run`.
    pub(super) fn outputs(&self, l: usize) -> &[[u32; 4]] {
        &self.quad.outputs[l]
    }
}
