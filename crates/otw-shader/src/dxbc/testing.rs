//! What the interpreter's tests share with the tests of the crates above
//! (`otw-vm`'s, which run shaders compiled by OTW's own HLSL compiler):
//! bindings that answer with what they were asked, and the checks that a
//! helper run, a quad and a pixel at a time agree. Built for this crate's
//! tests and with the `testing` feature (a dev-dependency's).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cell::Cell;

use super::{execute, execute_quad, quad::ALL, Bindings, Invocation, Lanes4, Lod, Quad, Shader};

pub fn fb(v: [f32; 4]) -> [u32; 4] {
    v.map(f32::to_bits)
}

pub fn bf(v: [u32; 4]) -> [f32; 4] {
    v.map(f32::from_bits)
}


/// Constant buffers as rows of floats or bits; textures answering with
/// what they were asked.
#[derive(Default)]
pub struct Fake {
    pub constants: Vec<Vec<[u32; 4]>>,
    pub sampled: Cell<Option<(u32, u32)>>,
    /// Per interface slot: the function table and `this`.
    pub interfaces: Vec<(u32, [u32; 4])>,
}

impl Bindings for Fake {
    fn constant(&self, slot: u32, index: u32) -> [u32; 4] {
        self.constants.get(slot as usize).and_then(|c| c.get(index as usize)).copied().unwrap_or_default()
    }

    fn sample(&self, texture: u32, sampler: u32, coord: [f32; 4], lod: Lod, compare: Option<f32>, _offset: [i32; 3]) -> [f32; 4] {
        self.sampled.set(Some((texture, sampler)));
        if let Some(reference) = compare {
            return [reference * 10.0, 0.0, 0.0, 0.0];
        }
        match lod {
            Lod::Level(lod) => [lod, 0.0, coord[0], coord[1]],
            Lod::Gradient { .. } => [coord[0], coord[1], 0.5, 1.0],
        }
    }

    fn load(&self, _texture: u32, coord: [i32; 4], _offset: [i32; 3]) -> [u32; 4] {
        fb([coord[0] as f32, coord[1] as f32, coord[2] as f32, 0.0])
    }

    fn resinfo(&self, _texture: u32, _mip: u32) -> [f32; 4] {
        [64.0, 32.0, 1.0, 7.0]
    }

    /// What it was asked: texture and channel, the reference (-1: none),
    /// the offset.
    fn gather(&self, texture: u32, sampler: u32, coord: [f32; 4], channel: u32, compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
        self.sampled.set(Some((texture, sampler)));
        assert_eq!(&coord[..2], &[0.25, 0.75]);
        [(texture * 10 + channel) as f32, compare.unwrap_or(-1.0), offset[0] as f32, offset[1] as f32]
    }

    fn interface(&self, slot: u32) -> (u32, [u32; 4]) {
        self.interfaces.get(slot as usize).copied().unwrap_or((u32::MAX, [0; 4]))
    }
}


/// A pseudo-random input component from `seed`: mostly small floats,
/// now and then 0, 1 or 2 (WebRender's flags).
pub fn noise(seed: &mut u32) -> u32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    match *seed % 8 {
        0 => *seed % 3,
        1 => 0,
        _ => (((*seed >> 8) % 2048) as f32 / 64.0 - 8.0).to_bits(),
    }
}

/// The steps a run of these checks may take before it is a runaway loop.
/// The random inputs send loops both ways: `ps_flow`'s (a count from a
/// constant buffer, left by a `break` once a sum of an input passes 10)
/// never ends for an input of 0 or less, in 241 of 400 and 103 of 300
/// rounds of the two quad checks. At the interpreter's own limit
/// ([`super::STEP_LIMIT`], 4 million) those runs were all of the time the
/// checks took: 137 s and 105 s for the two quad tests in a test build,
/// against a second or two with this one (#937). What the checks pin is
/// that a quad and its pixels fail alike, which a smaller limit shows as
/// well, as long as it is well above the longest run that ends: the same
/// rounds fail at a quarter of it (12,500) as at 4 million, bit for bit
/// the same comparisons, and [`runs_end_far_below_the_checks_limit`] says
/// so for a shader.
pub const CHECK_STEP_LIMIT: u32 = 50_000;

fn invocation(shader: &Shader) -> Invocation {
    let mut inv = Invocation::new(shader);
    inv.step_limit = CHECK_STEP_LIMIT;
    inv
}

fn quad_of(shader: &Shader) -> Quad {
    let mut quad = Quad::new(shader);
    quad.step_limit = CHECK_STEP_LIMIT;
    quad
}

/// The derivative points a neighbour's run records, through the whole
/// program and through its helper: the same, bit for bit, input for
/// input; and the pixel's own run after them gives the same outputs.
pub fn helper_records_the_same(shader: &Shader, name: &str) {
    let mut seed = 0x1234_5678u32;
    let (mut whole, mut helper) = (invocation(shader), invocation(shader));
    let bits = |v: &[[f32; 4]]| v.iter().map(|v| v.map(f32::to_bits)).collect::<Vec<_>>();
    for round in 0..300 {
        let inputs: Vec<[u32; 4]> = (0..whole.inputs.len()).map(|_| core::array::from_fn(|_| noise(&mut seed))).collect();
        whole.inputs.clone_from(&inputs);
        helper.inputs.clone_from(&inputs);
        whole.record_derivatives();
        helper.record_derivatives();
        let a = execute(shader, &mut whole, &Fake::default());
        let b = super::execute_helper(shader, &mut helper, &Fake::default());
        assert_eq!(a.is_ok(), b.is_ok(), "{name} round {round}");
        let (x, y) = (whole.take_recorded(), helper.take_recorded());
        assert_eq!(bits(&x), bits(&y), "{name} round {round}");
        whole.use_derivatives(x.clone(), x, [1.0, -1.0]);
        helper.use_derivatives(y.clone(), y, [1.0, -1.0]);
        let _ = execute(shader, &mut whole, &Fake::default());
        let _ = execute(shader, &mut helper, &Fake::default());
        assert_eq!(whole.outputs, helper.outputs, "{name} round {round}");
        assert_eq!(whole.discarded, helper.discarded, "{name} round {round}");
    }
}


/// Bindings whose samples answer with the coordinate and the gradients
/// (so an implicit level of detail shows), constants a function of their
/// place.
pub struct LaneBindings;

impl Bindings for LaneBindings {
    fn constant(&self, slot: u32, index: u32) -> [u32; 4] {
        fb([slot as f32 + 0.5, index as f32 * 0.25, 1.0, -(index as f32)])
    }

    fn sample(&self, _texture: u32, _sampler: u32, coord: [f32; 4], lod: Lod, compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
        let c = compare.unwrap_or(0.0) + offset[0] as f32;
        match lod {
            Lod::Gradient { ddx, ddy, bias } => [coord[0] + c, ddx[0] * 3.0 + ddy[1], ddx[1] - ddy[0] * 5.0 + bias, coord[1]],
            Lod::Level(level) => [level, coord[0] + c, coord[1], 0.25],
        }
    }

    fn load(&self, _texture: u32, coord: [i32; 4], _offset: [i32; 3]) -> [u32; 4] {
        fb([coord[0] as f32, coord[1] as f32, coord[2] as f32, 0.0])
    }

    fn resinfo(&self, _texture: u32, _mip: u32) -> [f32; 4] {
        [64.0, 32.0, 1.0, 7.0]
    }
}

/// A quad's inputs, `count` registers per lane. `smooth`: as a primitive
/// gives them (each component flat across the quad, or a plane: a value
/// plus steps across and down; WebRender's flags always flat); otherwise
/// every lane's on its own.
pub fn quad_inputs(seed: &mut u32, count: usize, smooth: bool) -> [Vec<[u32; 4]>; 4] {
    let mut lanes: [Vec<[u32; 4]>; 4] = core::array::from_fn(|_| vec![[0; 4]; count]);
    for r in 0..count {
        for c in 0..4 {
            if !smooth {
                for lane in lanes.iter_mut() {
                    lane[r][c] = noise(seed);
                }
                continue;
            }
            let base = noise(seed);
            let flat = base <= 2 || noise(seed) % 2 == 0;
            let step = |seed: &mut u32| f32::from_bits(noise(seed)).clamp(-8.0, 8.0) / 16.0;
            let (dx, dy) = (step(seed), step(seed));
            for (l, lane) in lanes.iter_mut().enumerate() {
                lane[r][c] = if flat { base } else { (f32::from_bits(base) + dx * (l & 1) as f32 + dy * (l >> 1) as f32).to_bits() };
            }
        }
    }
    lanes
}

/// The four lanes of a quad give what four pixel-at-a-time runs give,
/// each with its neighbours' runs recorded for its derivatives, bit for
/// bit, on smooth random inputs. Runs that take a derivative with a lane
/// off or discarded (undefined in D3D, and where the old runs went their
/// own ways) are counted, not compared. Returns (compared, divergent).
pub fn quad_runs_as_pixels_do(shader: &Shader, name: &str) -> (usize, usize) {
    assert!(shader.runs_quads(), "{name} runs a quad at a time");
    let mut seed = 0x9E37_79B9u32;
    let (mut compared, mut divergent) = (0, 0);
    let count = invocation(shader).inputs.len();
    let sign = |odd: bool| if odd { -1.0 } else { 1.0 };
    for round in 0..300 {
        let lanes = quad_inputs(&mut seed, count, true);
        let mut quad = quad_of(shader);
        quad.inputs = lanes.clone();
        let result = execute_quad(shader, &mut quad, &LaneBindings, Lanes4 { pixels: ALL, derivatives: true });
        if quad.divergent {
            divergent += 1;
            continue;
        }
        compared += 1;
        for l in 0..4 {
            let mut inv = invocation(shader);
            let record = |inputs: &Vec<[u32; 4]>, inv: &mut Invocation| {
                inv.inputs.clone_from(inputs);
                inv.record_derivatives();
                let _ = super::execute_helper(shader, inv, &LaneBindings);
                inv.take_recorded()
            };
            let x = record(&lanes[l ^ 1], &mut inv);
            let y = record(&lanes[l ^ 2], &mut inv);
            inv.inputs.clone_from(&lanes[l]);
            inv.use_derivatives(x, y, [sign(l & 1 != 0), sign(l & 2 != 0)]);
            let alone = execute(shader, &mut inv, &LaneBindings);
            assert_eq!(result.is_ok(), alone.is_ok(), "{name} round {round} lane {l}");
            assert_eq!(quad.discarded & (1 << l) != 0, inv.discarded, "{name} round {round} lane {l}");
            if !inv.discarded {
                assert_eq!(quad.outputs[l], inv.outputs, "{name} round {round} lane {l}");
                assert_eq!(quad.depth[l], inv.depth, "{name} round {round} lane {l}");
            }
        }
    }
    println!("{name}: {compared} quads compared, {divergent} with divergent derivatives");
    (compared, divergent)
}

/// Without derivatives, each lane of a quad is a pixel on its own: with
/// every lane's inputs random (so ifs, loops, switches and discards go
/// different ways in different lanes), each running lane gives what a
/// run of its own gives, and the lanes that are not pixels change
/// nothing.
pub fn quad_lanes_run_as_alone(shader: &Shader, name: &str) {
    assert!(shader.runs_quads(), "{name} runs a quad at a time");
    let mut seed = 0x0BAD_5EEDu32;
    let count = invocation(shader).inputs.len();
    for round in 0..400 {
        let lanes = quad_inputs(&mut seed, count, false);
        let pixels = if round % 3 == 0 { ALL } else { (noise(&mut seed) % 15 + 1) as u8 };
        let mut quad = quad_of(shader);
        quad.inputs = lanes.clone();
        let result = execute_quad(shader, &mut quad, &LaneBindings, Lanes4 { pixels, derivatives: false });
        let alone: Vec<(usize, Invocation, bool)> = (0..4)
            .filter(|l| pixels & (1 << l) != 0)
            .map(|l| {
                let mut inv = invocation(shader);
                inv.inputs.clone_from(&lanes[l]);
                inv.no_derivatives();
                let ok = execute(shader, &mut inv, &LaneBindings).is_ok();
                (l, inv, ok)
            })
            .collect();
        // A runaway loop in one pixel fails the draw either way.
        assert_eq!(result.is_ok(), alone.iter().all(|a| a.2), "{name} round {round}");
        if result.is_err() {
            continue;
        }
        for (l, inv, _) in alone {
            assert_eq!(quad.discarded & (1 << l) != 0, inv.discarded, "{name} round {round} lane {l}");
            if !inv.discarded {
                assert_eq!(quad.outputs[l], inv.outputs, "{name} round {round} lane {l} pixels {pixels:04b}");
            }
        }
    }
}

/// A quad run by its plan ([`super::quad::Plan`], #1799) gives what the
/// plain quad gives, bit for bit: outputs, depths, discards, whether a
/// derivative diverged, and whether the run ends; on smooth inputs with
/// derivatives and on random ones without, all lanes pixels or some.
/// Returns how many rounds were compared.
pub fn planned_quad_runs_as_the_plain_quad(shader: &Shader, name: &str) -> usize {
    assert!(shader.runs_quads(), "{name} runs a quad at a time");
    let mut seed = 0x51A7_E5EDu32;
    let count = invocation(shader).inputs.len();
    let mut rounds = 0;
    for round in 0..400 {
        let smooth = round % 2 == 0;
        let lanes = quad_inputs(&mut seed, count, smooth);
        let pixels = if round % 3 == 0 { ALL } else { (noise(&mut seed) % 15 + 1) as u8 };
        let run = |plain: bool| {
            let mut quad = quad_of(shader);
            quad.plain = plain;
            quad.inputs = lanes.clone();
            let result = execute_quad(shader, &mut quad, &LaneBindings, Lanes4 { pixels, derivatives: smooth });
            (result.is_ok(), quad)
        };
        let ((ok, planned), (plain_ok, plain)) = (run(false), run(true));
        assert_eq!(ok, plain_ok, "{name} round {round}");
        assert_eq!(planned.outputs, plain.outputs, "{name} round {round}");
        assert_eq!(planned.depth.map(|d| d.map(f32::to_bits)), plain.depth.map(|d| d.map(f32::to_bits)), "{name} round {round}");
        assert_eq!((planned.discarded, planned.divergent), (plain.discarded, plain.divergent), "{name} round {round}");
        rounds += 1;
    }
    rounds
}

/// No run of `shader` on the checks' inputs ends between a quarter of
/// [`CHECK_STEP_LIMIT`] and the whole of it: the limit is not near a run
/// that ends, where a quad (which steps while any lane runs) and a pixel
/// alone would be cut off differently. Returns how many of the rounds ran
/// away.
pub fn runs_end_far_below_the_checks_limit(shader: &Shader, name: &str) -> usize {
    let mut seed = 0x9E37_79B9u32;
    let count = Invocation::new(shader).inputs.len();
    let mut runaway = 0;
    for round in 0..200 {
        let smooth = round % 2 == 0;
        let lanes = quad_inputs(&mut seed, count, smooth);
        let ended = |limit: u32| {
            let mut quad = Quad::new(shader);
            quad.step_limit = limit;
            quad.inputs = lanes.clone();
            execute_quad(shader, &mut quad, &LaneBindings, Lanes4 { pixels: ALL, derivatives: smooth }).is_ok()
        };
        let whole = ended(CHECK_STEP_LIMIT);
        assert_eq!(ended(CHECK_STEP_LIMIT / 4), whole, "{name} round {round}: a run that ends takes over {} steps", CHECK_STEP_LIMIT / 4);
        runaway += usize::from(!whole);
    }
    runaway
}
