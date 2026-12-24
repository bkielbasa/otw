//! The pixel stage's fast paths (#1799): work a draw does once that the
//! plain path did for every pixel. Each gives the plain path's pixels bit
//! for bit; the tests draw both ways (`set_plain`) and compare.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{Primitive, PsInput, Vertex};

/// Tests: draw by the plain paths only (the reference the fast ones are
/// compared with). One switch for every thread, since a draw's bands run
/// on others; the tests that turn it hold `PLAIN_LOCK`.
#[cfg(test)]
static PLAIN: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
#[cfg(test)]
pub(super) static PLAIN_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
pub(super) fn set_plain(plain: bool) {
    PLAIN.store(plain, core::sync::atomic::Ordering::SeqCst);
}

/// Whether the fast paths are off (only ever, in tests).
#[inline]
pub(super) fn plain() -> bool {
    #[cfg(test)]
    return PLAIN.load(core::sync::atomic::Ordering::Relaxed);
    #[cfg(not(test))]
    false
}

/// The primitives' vertex values cut down to the ones the pixel shader
/// reads (`links`' values, in order), with the links and the flat and
/// linear flags (`setup.flat`, `setup.linear`) renumbered for them; None
/// (nothing changed) when every value is read, or a vertex lacks one. The
/// rasterizer interpolates every value of a vertex for every pixel: of
/// the 56 of the WebRender bench's vertex shader a brush reads a dozen or
/// so. Each value is interpolated on its own, so the ones kept come out
/// as they did.
pub(super) fn compact_inputs(primitives: &mut [(Primitive, u32)], links: &[PsInput], flat: &[bool], linear: &[bool]) -> Option<(Vec<PsInput>, Vec<bool>, Vec<bool>)> {
    if plain() {
        return None;
    }
    let mut used: Vec<usize> = links.iter().filter_map(|l| if let PsInput::Value { index, .. } = *l { Some(index) } else { None }).collect();
    used.sort_unstable();
    used.dedup();
    let shortest = |p: &Primitive| -> usize {
        match p {
            Primitive::Triangle(t) => t.iter().map(|v| v.values.len()).min().unwrap_or(0),
            Primitive::Line(l) => l.iter().map(|v| v.values.len()).min().unwrap_or(0),
            Primitive::Point(v) => v.values.len(),
        }
    };
    let shortest = primitives.iter().map(|(p, _)| shortest(p)).min()?;
    if used.len() >= shortest || used.last().is_some_and(|&i| i >= shortest) {
        return None;
    }
    let keep = |v: &mut Vertex| {
        for (k, &i) in used.iter().enumerate() {
            v.values[k] = v.values[i];
        }
        v.values.truncate(used.len());
    };
    for (p, _) in primitives.iter_mut() {
        match p {
            Primitive::Triangle(t) => t.iter_mut().for_each(keep),
            Primitive::Line(l) => l.iter_mut().for_each(keep),
            Primitive::Point(v) => keep(v),
        }
    }
    let renumber = |index: usize| used.binary_search(&index).unwrap_or(usize::MAX);
    let links = links
        .iter()
        .map(|l| match *l {
            PsInput::Value { register, component, index } => PsInput::Value { register, component, index: renumber(index) },
            ref other => other.clone(),
        })
        .collect();
    let flags = |all: &[bool]| used.iter().map(|&i| all.get(i).copied().unwrap_or(false)).collect();
    Some((links, flags(flat), flags(linear)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vertex(values: &[f32]) -> Vertex {
        Vertex::new([0.0, 0.0, 0.0, 1.0], values.to_vec())
    }

    #[test]
    fn only_the_values_the_pixel_shader_reads_are_kept_renumbered() {
        let _lock = PLAIN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let values: Vec<f32> = (0..12).map(|i| i as f32).collect();
        let mut primitives = vec![(Primitive::Triangle([vertex(&values), vertex(&values), vertex(&values)]), 0), (Primitive::Point(vertex(&values)), 1)];
        let links = vec![
            PsInput::Value { register: 1, component: 0, index: 9 },
            PsInput::Position { register: 0, mask: 0xF },
            PsInput::Value { register: 1, component: 1, index: 2 },
            PsInput::Value { register: 2, component: 0, index: 9 },
        ];
        let mut flat = vec![false; 12];
        flat[9] = true;
        let mut linear = vec![false; 12];
        linear[2] = true;
        let (links, flat, linear) = compact_inputs(&mut primitives, &links, &flat, &linear).unwrap();
        let Primitive::Triangle(t) = &primitives[0].0 else { panic!() };
        assert!(t.iter().all(|v| v.values == [2.0, 9.0]));
        let Primitive::Point(p) = &primitives[1].0 else { panic!() };
        assert_eq!(p.values, [2.0, 9.0]);
        let indices: Vec<usize> = links.iter().filter_map(|l| if let PsInput::Value { index, .. } = *l { Some(index) } else { None }).collect();
        assert_eq!(indices, [1, 0, 1]);
        assert!(matches!(links[1], PsInput::Position { register: 0, mask: 0xF }));
        assert_eq!((flat, linear), (vec![false, true], vec![true, false]));
    }

    #[test]
    fn a_shader_reading_every_value_or_past_a_vertex_changes_nothing() {
        let _lock = PLAIN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let mut primitives = vec![(Primitive::Point(vertex(&[1.0, 2.0])), 0)];
        let all = [PsInput::Value { register: 0, component: 0, index: 0 }, PsInput::Value { register: 0, component: 1, index: 1 }];
        assert!(compact_inputs(&mut primitives, &all, &[], &[]).is_none());
        let past = [PsInput::Value { register: 0, component: 0, index: 5 }];
        assert!(compact_inputs(&mut primitives, &past, &[], &[]).is_none());
        let Primitive::Point(p) = &primitives[0].0 else { panic!() };
        assert_eq!(p.values, [1.0, 2.0]);
    }
}
