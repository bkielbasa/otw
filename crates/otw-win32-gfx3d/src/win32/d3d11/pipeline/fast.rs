//! The pixel stage's fast paths (#1799): work a draw does once that the
//! plain path did for every pixel. Each gives the plain path's pixels bit
//! for bit; the tests draw both ways (`Stage::plain`) and compare.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{format, sample_2d, Address, Primitive, PsInput, RasterSampler, Sampler, Stage, Texture, Vertex, View};

/// The one level a sample of a 2D view reads when its level of detail
/// cannot change it (`Binds::sample`'s `lod_unseen`: one level, filtered
/// alike magnified or minified), with what `Binds::sample_level` works
/// out for every sample found once per band (#1946): the view's format,
/// the level's size, bytes and rows, the filter. Not for what
/// `sample_level` does more for (planes, block compression, arrays, 1D,
/// 3D and cube views, comparisons, gathers).
#[derive(Clone, Copy)]
pub(super) struct Level<'a> {
    data: &'a [u8],
    format: u32,
    w: u32,
    h: u32,
    size: usize,
    row: usize,
    sampler: RasterSampler,
}

impl<'a> Level<'a> {
    /// Level `mip` of `view` of `t` sampled through `s`, `linear` or not.
    pub(super) fn of(stage: &Stage, view: &View, t: &'a Texture, s: &Sampler, mip: u32, linear: bool) -> Option<Level<'a>> {
        if plain(stage) {
            return None;
        }
        let format = view.format_of(t);
        let mip = mip.min(t.mips - 1);
        let (w, h, _) = t.mip_size(mip);
        if t.plane(format, mip).is_some() || t.is_compressed() || matches!(view.dimension, 2 | 3 | 5 | 8 | 9 | 10) {
            return None;
        }
        let data = t.data.get(t.subresource(mip, view.first_slice.min(t.array - 1)))?;
        let size = t.element_size();
        let sampler = RasterSampler { linear, address_u: Address::from_d3d(s.address[0]), address_v: Address::from_d3d(s.address[1]), border: s.border };
        Some(Level { data, format, w, h, size, row: w as usize * size, sampler })
    }

    /// What `Binds::sample` gives for a sample of it at `coord`: its one
    /// tap of `sample_level`, with the same arithmetic (the tap's offset
    /// along a zero axis, the sum over one tap) so that every bit is the
    /// same, a -0.0 coordinate included.
    #[inline]
    pub(super) fn sample(&self, coord: [f32; 4], offset: [i32; 3]) -> [f32; 4] {
        let along = (0.0f32 + 0.5) / 1.0 - 0.5;
        let mut at = coord;
        at[0] += 0.0 * along;
        at[1] += 0.0 * along;
        let (w, h) = (self.w, self.h);
        let (u, v) = (at[0] + offset[0] as f32 / w as f32, at[1] + offset[1] as f32 / h as f32);
        let fetch = |x: i32, y: i32| -> [f32; 4] {
            let at = y as usize * self.row + x as usize * self.size;
            self.data.get(at..at + self.size).map(|b| format::read_f32(self.format, b)).unwrap_or([0.0; 4])
        };
        let texel = sample_2d(&self.sampler, w as i32, h as i32, u, v, &fetch);
        let mut sum = [0.0f32; 4];
        for i in 0..4 {
            sum[i] += texel[i] / 1.0;
        }
        sum
    }
}

/// Whether the fast paths are off for a draw with this pixel stage (only
/// ever in tests, `Stage::plain`: the reference the fast paths are
/// compared with). The draw's own switch, not a process-wide one: a
/// process-wide one, flipped by one test, sent the other tests' draws
/// down the plain paths too (an allocation count once saw 6.25 an
/// instance, #1799).
#[inline]
pub(super) fn plain(ps: &Stage) -> bool {
    #[cfg(test)]
    return ps.plain;
    #[cfg(not(test))]
    {
        let _ = ps;
        false
    }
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
        let mut primitives = vec![(Primitive::Point(vertex(&[1.0, 2.0])), 0)];
        let all = [PsInput::Value { register: 0, component: 0, index: 0 }, PsInput::Value { register: 0, component: 1, index: 1 }];
        assert!(compact_inputs(&mut primitives, &all, &[], &[]).is_none());
        let past = [PsInput::Value { register: 0, component: 0, index: 5 }];
        assert!(compact_inputs(&mut primitives, &past, &[], &[]).is_none());
        let Primitive::Point(p) = &primitives[0].0 else { panic!() };
        assert_eq!(p.values, [1.0, 2.0]);
    }
}
