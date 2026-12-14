//! Variable fonts (OpenType font variations, #374): the axes a font
//! varies along and its named instances (`fvar`), the user's axis values
//! made the normalized coordinates the other tables work in (`avar`), and
//! a glyph's outline and advance at those coordinates: point deltas of
//! `gvar` (with the deltas of points a variation leaves out inferred from
//! their neighbours, "IUP") and advance deltas of `HVAR`'s item
//! variation store. DirectWrite (`dwrite`) hands these out on faces and
//! font resources; `fonts::FaceData` draws a face's glyphs with them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

fn be16(table: &[u8], at: usize) -> Option<u16> {
    table.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]))
}

fn be32(table: &[u8], at: usize) -> Option<u32> {
    table.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn fixed(v: u32) -> f32 {
    v as i32 as f32 / 65536.0
}

fn f2dot14(v: u16) -> f32 {
    v as i16 as f32 / 16384.0
}

/// One axis of `fvar`: its tag, its range and default in user units
/// (e.g. weight 100 to 900), whether it is hidden from the user, and the
/// `name` entry of its name.
#[derive(Clone, Debug, PartialEq)]
pub struct Axis {
    pub tag: [u8; 4],
    pub min: f32,
    pub default: f32,
    pub max: f32,
    pub hidden: bool,
    pub name_id: u16,
}

/// A named instance of `fvar`: its subfamily name's `name` entry, and a
/// value for each axis.
#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    pub name_id: u16,
    pub values: Vec<f32>,
}

/// The axes of an `fvar` table (none if it is not one).
pub fn axes(fvar: &[u8]) -> Vec<Axis> {
    let (Some(offset), Some(count), Some(size)) = (be16(fvar, 4), be16(fvar, 8), be16(fvar, 10)) else { return Vec::new() };
    if be16(fvar, 0) != Some(1) || size < 20 {
        return Vec::new();
    }
    (0..count as usize)
        .map_while(|i| {
            let at = offset as usize + i * size as usize;
            let tag = fvar.get(at..at + 4)?;
            Some(Axis {
                tag: [tag[0], tag[1], tag[2], tag[3]],
                min: fixed(be32(fvar, at + 4)?),
                default: fixed(be32(fvar, at + 8)?),
                max: fixed(be32(fvar, at + 12)?),
                hidden: be16(fvar, at + 16)? & 1 != 0,
                name_id: be16(fvar, at + 18)?,
            })
        })
        .collect()
}

/// The named instances of an `fvar` table.
pub fn instances(fvar: &[u8]) -> Vec<Instance> {
    let (Some(offset), Some(axes), Some(axis_size), Some(count), Some(size)) =
        (be16(fvar, 4), be16(fvar, 8), be16(fvar, 10), be16(fvar, 12), be16(fvar, 14))
    else {
        return Vec::new();
    };
    let (axes, size) = (axes as usize, size as usize);
    if be16(fvar, 0) != Some(1) || size < 4 + axes * 4 {
        return Vec::new();
    }
    let first = offset as usize + axes * axis_size as usize;
    (0..count as usize)
        .map_while(|i| {
            let at = first + i * size;
            let name_id = be16(fvar, at)?;
            let values = (0..axes).map(|a| be32(fvar, at + 4 + a * 4).map(fixed)).collect::<Option<Vec<f32>>>()?;
            Some(Instance { name_id, values })
        })
        .collect()
}

/// `avar`'s segment map of axis `axis` applied to a normalized value.
fn avar_map(avar: &[u8], axis: usize, value: f32) -> f32 {
    let Some(count) = be16(avar, 6) else { return value };
    if axis >= count as usize {
        return value;
    }
    let mut at = 8;
    for _ in 0..axis {
        let Some(pairs) = be16(avar, at) else { return value };
        at += 2 + pairs as usize * 4;
    }
    let Some(pairs) = be16(avar, at) else { return value };
    let map: Vec<(f32, f32)> = (0..pairs as usize)
        .map_while(|i| Some((f2dot14(be16(avar, at + 2 + i * 4)?), f2dot14(be16(avar, at + 4 + i * 4)?))))
        .collect();
    if map.len() < 3 {
        return value;
    }
    for i in 0..map.len() {
        let (from, to) = map[i];
        if value == from {
            return to;
        }
        if value < from {
            let Some(&(from0, to0)) = i.checked_sub(1).and_then(|j| map.get(j)) else { return to };
            return to0 + (to - to0) * (value - from0) / (from - from0);
        }
    }
    map.last().map_or(value, |m| m.1)
}

/// The user's axis values (one per axis; missing ones the defaults) as
/// normalized coordinates: -1 at the minimum, 0 at the default, 1 at the
/// maximum, through `avar`, at `F2DOT14`'s precision.
pub fn normalize(axes: &[Axis], avar: Option<&[u8]>, values: &[f32]) -> Vec<f32> {
    axes.iter()
        .enumerate()
        .map(|(i, axis)| {
            let v = values.get(i).copied().unwrap_or(axis.default).clamp(axis.min.min(axis.default), axis.max.max(axis.default));
            let mut n = if v < axis.default {
                -(axis.default - v) / (axis.default - axis.min)
            } else if v > axis.default {
                (v - axis.default) / (axis.max - axis.default)
            } else {
                0.0
            };
            if let Some(avar) = avar {
                n = avar_map(avar, i, n);
            }
            (n.clamp(-1.0, 1.0) * 16384.0).round() / 16384.0
        })
        .collect()
}

/// How much of a variation applies at `coords`: the product over the
/// axes of where each coordinate is in the variation's region (peak, and
/// start and end; without them the region from 0 to the peak).
fn tuple_scalar(coords: &[f32], peak: &[f32], region: Option<(&[f32], &[f32])>) -> f32 {
    let mut scalar = 1.0;
    for (i, &peak) in peak.iter().enumerate() {
        let v = coords.get(i).copied().unwrap_or(0.0);
        if peak == 0.0 || v == peak {
            continue;
        }
        let (start, end) = match region {
            Some((starts, ends)) => (starts.get(i).copied().unwrap_or(0.0), ends.get(i).copied().unwrap_or(0.0)),
            None => (peak.min(0.0), peak.max(0.0)),
        };
        // A region that is not one (the wrong way round, or across 0)
        // leaves the axis out.
        if start > peak || peak > end || (start < 0.0 && end > 0.0) {
            continue;
        }
        if v < start || v > end {
            return 0.0;
        }
        scalar *= if v < peak { (v - start) / (peak - start) } else { (end - v) / (end - peak) };
    }
    scalar
}

/// Packed point numbers at `at`: None for "all points".
fn packed_points(data: &[u8], at: &mut usize) -> Option<Option<Vec<usize>>> {
    let first = *data.get(*at)? as usize;
    *at += 1;
    let count = if first & 0x80 != 0 {
        let low = *data.get(*at)? as usize;
        *at += 1;
        ((first & 0x7F) << 8) | low
    } else {
        first
    };
    if count == 0 {
        return Some(None);
    }
    let mut points = Vec::with_capacity(count);
    let mut point = 0usize;
    while points.len() < count {
        let control = *data.get(*at)?;
        *at += 1;
        let run = (control & 0x7F) as usize + 1;
        for _ in 0..run {
            let step = if control & 0x80 != 0 {
                let v = be16(data, *at)? as usize;
                *at += 2;
                v
            } else {
                let v = *data.get(*at)? as usize;
                *at += 1;
                v
            };
            point += step;
            points.push(point);
        }
    }
    points.truncate(count);
    Some(Some(points))
}

/// `count` packed deltas at `at`.
fn packed_deltas(data: &[u8], at: &mut usize, count: usize) -> Option<Vec<f32>> {
    let mut deltas = Vec::with_capacity(count);
    while deltas.len() < count {
        let control = *data.get(*at)?;
        *at += 1;
        let run = (control & 0x3F) as usize + 1;
        for _ in 0..run {
            let value = match control & 0xC0 {
                0x80 => 0,
                0x40 => {
                    let v = be16(data, *at)? as i16 as i32;
                    *at += 2;
                    v
                }
                0xC0 => {
                    let v = be32(data, *at)? as i32;
                    *at += 4;
                    v
                }
                _ => {
                    let v = *data.get(*at)? as i8 as i32;
                    *at += 1;
                    v
                }
            };
            deltas.push(value as f32);
        }
    }
    deltas.truncate(count);
    Some(deltas)
}

/// One coordinate's inferred delta for a point between two referenced
/// points (their coordinates `c1`, `c2` and deltas `d1`, `d2`).
fn infer(c: f32, c1: f32, d1: f32, c2: f32, d2: f32) -> f32 {
    if c1 == c2 {
        return if d1 == d2 { d1 } else { 0.0 };
    }
    let (c1, d1, c2, d2) = if c1 > c2 { (c2, d2, c1, d1) } else { (c1, d1, c2, d2) };
    if c <= c1 {
        d1
    } else if c >= c2 {
        d2
    } else {
        d1 + (c - c1) * (d2 - d1) / (c2 - c1)
    }
}

/// Deltas of the points a variation left out, inferred contour by
/// contour from the nearest referenced points before and after them
/// ("interpolate untouched points", IUP). Points of no contour (a
/// glyph's phantom points) stay without.
fn infer_untouched(points: &[(f32, f32)], ends: &[usize], deltas: &mut [(f32, f32)], touched: &[bool]) {
    let mut first = 0;
    for &last in ends {
        if last < first || last >= points.len() {
            break;
        }
        let referenced: Vec<usize> = (first..=last).filter(|&i| touched[i]).collect();
        match referenced.len() {
            0 => {}
            1 => {
                let d = deltas[referenced[0]];
                deltas[first..=last].fill(d);
            }
            n => {
                for k in 0..n {
                    let (a, b) = (referenced[k], referenced[(k + 1) % n]);
                    // The points after `a` up to `b`, around the contour.
                    let mut i = if a == last { first } else { a + 1 };
                    while i != b {
                        let (p, pa, pb, da, db) = (points[i], points[a], points[b], deltas[a], deltas[b]);
                        deltas[i] = (infer(p.0, pa.0, da.0, pb.0, db.0), infer(p.1, pa.1, da.1, pb.1, db.1));
                        i = if i == last { first } else { i + 1 };
                    }
                }
            }
        }
        first = last + 1;
    }
}

/// The summed `gvar` deltas of a glyph's points at `coords`: `points`
/// are its points in font units, the last four its phantom points (left
/// and right side, top and bottom), and `ends` the last point of each
/// contour (none for a composite glyph, whose points are its components'
/// offsets and whose left-out points have no delta). None when the glyph
/// does not vary.
pub fn glyph_deltas(gvar: &[u8], glyph: u16, coords: &[f32], points: &[(f32, f32)], ends: &[usize]) -> Option<Vec<(f32, f32)>> {
    if coords.iter().all(|&c| c == 0.0) {
        return None;
    }
    let axes = be16(gvar, 4)? as usize;
    let shared_count = be16(gvar, 6)? as usize;
    let shared_at = be32(gvar, 8)? as usize;
    let glyphs = be16(gvar, 12)?;
    let long = be16(gvar, 14)? & 1 != 0;
    let array = be32(gvar, 16)? as usize;
    if glyph >= glyphs {
        return None;
    }
    let offset = |g: usize| if long { be32(gvar, 20 + g * 4).map(|v| v as usize) } else { be16(gvar, 20 + g * 2).map(|v| v as usize * 2) };
    let (start, end) = (offset(glyph as usize)?, offset(glyph as usize + 1)?);
    if end <= start {
        return None;
    }
    let data = gvar.get(array + start..array + end)?;
    let tuples = be16(data, 0)?;
    let mut serialized = be16(data, 2)? as usize;
    let shared_points = if tuples & 0x8000 != 0 { packed_points(data, &mut serialized)? } else { None };
    let tuple = |at: usize| -> Option<Vec<f32>> { (0..axes).map(|i| be16(gvar, at + i * 2).map(f2dot14)).collect() };
    let mut total = vec![(0.0f32, 0.0f32); points.len()];
    let mut header = 4;
    let mut varied = false;
    for _ in 0..(tuples & 0x0FFF) {
        let size = be16(data, header)? as usize;
        let index = be16(data, header + 2)?;
        header += 4;
        let peak = if index & 0x8000 != 0 {
            let peak = (0..axes).map(|i| be16(data, header + i * 2).map(f2dot14)).collect::<Option<Vec<f32>>>()?;
            header += axes * 2;
            peak
        } else {
            let i = (index & 0x0FFF) as usize;
            if i >= shared_count {
                return None;
            }
            tuple(shared_at + i * axes * 2)?
        };
        let region = if index & 0x4000 != 0 {
            let read = |at: usize| (0..axes).map(|i| be16(data, at + i * 2).map(f2dot14)).collect::<Option<Vec<f32>>>();
            let (starts, ends) = (read(header)?, read(header + axes * 2)?);
            header += axes * 4;
            Some((starts, ends))
        } else {
            None
        };
        let here = serialized;
        serialized += size;
        let scalar = tuple_scalar(coords, &peak, region.as_ref().map(|(s, e)| (s.as_slice(), e.as_slice())));
        if scalar == 0.0 {
            continue;
        }
        let mut at = here;
        let numbers = if index & 0x2000 != 0 { packed_points(data, &mut at)? } else { shared_points.clone() };
        let count = numbers.as_ref().map_or(points.len(), Vec::len);
        let xs = packed_deltas(data, &mut at, count)?;
        let ys = packed_deltas(data, &mut at, count)?;
        let mut deltas = vec![(0.0f32, 0.0f32); points.len()];
        match numbers {
            None => {
                for (i, d) in deltas.iter_mut().enumerate() {
                    *d = (xs[i], ys[i]);
                }
            }
            Some(numbers) => {
                let mut touched = vec![false; points.len()];
                for (k, &n) in numbers.iter().enumerate() {
                    if n < points.len() {
                        deltas[n] = (xs[k], ys[k]);
                        touched[n] = true;
                    }
                }
                if !ends.is_empty() && touched.iter().any(|t| !t) {
                    infer_untouched(points, ends, &mut deltas, &touched);
                }
            }
        }
        for (t, d) in total.iter_mut().zip(&deltas) {
            t.0 += d.0 * scalar;
            t.1 += d.1 * scalar;
        }
        varied = true;
    }
    varied.then_some(total)
}

/// The delta of item (`outer`, `inner`) of an item variation store at
/// `coords`.
fn item_delta(store: &[u8], outer: usize, inner: usize, coords: &[f32]) -> Option<f32> {
    let regions = be32(store, 2)? as usize;
    let count = be16(store, 6)? as usize;
    if outer >= count {
        return None;
    }
    let data = store.get(be32(store, 8 + outer * 4)? as usize..)?;
    let items = be16(data, 0)? as usize;
    let words = be16(data, 2)?;
    let (long, words) = (words & 0x8000 != 0, (words & 0x7FFF) as usize);
    let used = be16(data, 4)? as usize;
    if inner >= items {
        return None;
    }
    let (big, small) = if long { (4, 2) } else { (2, 1) };
    let row = words * big + used.saturating_sub(words) * small;
    let mut at = 6 + used * 2 + inner * row;
    let axes = be16(store, regions)? as usize;
    let region_count = be16(store, regions + 2)? as usize;
    let mut delta = 0.0;
    for r in 0..used {
        let value = if r < words {
            let v = if long { be32(data, at)? as i32 } else { be16(data, at)? as i16 as i32 };
            at += big;
            v
        } else {
            let v = if long { be16(data, at)? as i16 as i32 } else { *data.get(at)? as i8 as i32 };
            at += small;
            v
        };
        let region = be16(data, 6 + r * 2)? as usize;
        if region >= region_count || value == 0 {
            continue;
        }
        let base = regions + 4 + region * axes * 6;
        let at_axis = |a: usize, k: usize| be16(store, base + a * 6 + k * 2).map(f2dot14);
        let (mut starts, mut peaks, mut ends) = (Vec::with_capacity(axes), Vec::with_capacity(axes), Vec::with_capacity(axes));
        for a in 0..axes {
            starts.push(at_axis(a, 0)?);
            peaks.push(at_axis(a, 1)?);
            ends.push(at_axis(a, 2)?);
        }
        let scalar = tuple_scalar(coords, &peaks, Some((&starts, &ends)));
        delta += value as f32 * scalar;
    }
    Some(delta)
}

/// The change of a glyph's advance width at `coords` by `HVAR`.
pub fn advance_delta(hvar: &[u8], glyph: u16, coords: &[f32]) -> Option<f32> {
    if coords.iter().all(|&c| c == 0.0) {
        return Some(0.0);
    }
    let store = hvar.get(be32(hvar, 4)? as usize..)?;
    let map = be32(hvar, 8)? as usize;
    let (outer, inner) = if map == 0 {
        (0, glyph as usize)
    } else {
        let format = *hvar.get(map)?;
        let entry = *hvar.get(map + 1)?;
        let (count, first) = if format == 1 { (be32(hvar, map + 2)? as usize, map + 6) } else { (be16(hvar, map + 2)? as usize, map + 4) };
        if count == 0 {
            return None;
        }
        let size = ((entry >> 4) & 3) as usize + 1;
        let bits = (entry & 0x0F) as u32 + 1;
        let at = first + (glyph as usize).min(count - 1) * size;
        let value = hvar.get(at..at + size)?.iter().fold(0u32, |v, &b| (v << 8) | u32::from(b));
        ((value >> bits) as usize, (value & ((1 << bits) - 1)) as usize)
    };
    item_delta(store, outer, inner, coords)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    fn f2(v: f32) -> [u8; 2] {
        ((v * 16384.0).round() as i16).to_be_bytes()
    }

    #[test]
    fn a_scalar_is_where_the_coordinate_is_between_0_and_the_peak() {
        assert_eq!(tuple_scalar(&[0.5], &[1.0], None), 0.5);
        assert_eq!(tuple_scalar(&[1.0], &[1.0], None), 1.0);
        assert_eq!(tuple_scalar(&[-0.5], &[1.0], None), 0.0, "the other side of the default");
        assert_eq!(tuple_scalar(&[0.0], &[1.0], None), 0.0);
        assert_eq!(tuple_scalar(&[0.3], &[0.0], None), 1.0, "a peak of 0 ignores the axis");
        assert_eq!(tuple_scalar(&[0.5, 0.5], &[1.0, 1.0], None), 0.25, "axes multiply");
        // An intermediate region from 0.25 to 1 peaking at 0.5.
        let (starts, ends) = ([0.25], [1.0]);
        assert_eq!(tuple_scalar(&[0.375], &[0.5], Some((&starts, &ends))), 0.5);
        assert_eq!(tuple_scalar(&[0.75], &[0.5], Some((&starts, &ends))), 0.5);
        assert_eq!(tuple_scalar(&[0.125], &[0.5], Some((&starts, &ends))), 0.0);
        // One across 0 is no region: the axis is left out.
        let (starts, ends) = ([-0.5], [1.0]);
        assert_eq!(tuple_scalar(&[0.125], &[0.5], Some((&starts, &ends))), 1.0);
    }

    #[test]
    fn packed_points_and_deltas_read_their_runs() {
        // 3 points: a run of 3 bytes (1, +2, +3 → 1, 3, 6); then "all".
        let data = [3, 0x02, 1, 2, 3, 0];
        let mut at = 0;
        assert_eq!(packed_points(&data, &mut at), Some(Some(vec![1, 3, 6])));
        assert_eq!(packed_points(&data, &mut at), Some(None));
        // Deltas: 2 bytes (-1, 5), 2 zeros, 1 word (300).
        let data = [0x01, 0xFF, 5, 0x81, 0x40, 0x01, 0x2C];
        let mut at = 0;
        assert_eq!(packed_deltas(&data, &mut at, 5), Some(vec![-1.0, 5.0, 0.0, 0.0, 300.0]));
        assert_eq!(at, data.len());
    }

    #[test]
    fn values_normalize_to_minus_one_zero_one_through_avar() {
        let wght = Axis { tag: *b"wght", min: 100.0, default: 400.0, max: 900.0, hidden: false, name_id: 256 };
        assert_eq!(normalize(&[wght.clone()], None, &[400.0]), [0.0]);
        assert_eq!(normalize(&[wght.clone()], None, &[100.0]), [-1.0]);
        assert_eq!(normalize(&[wght.clone()], None, &[650.0]), [0.5]);
        assert_eq!(normalize(&[wght.clone()], None, &[2000.0]), [1.0], "clamped to the range");
        assert_eq!(normalize(&[wght.clone()], None, &[]), [0.0], "no value: the default");
        // avar: -1→-1, 0→0, 0.5→0.25, 1→1.
        let mut avar = vec![0, 1, 0, 0, 0, 0, 0, 1, 0, 4];
        for (from, to) in [(-1.0, -1.0), (0.0, 0.0), (0.5, 0.25), (1.0, 1.0)] {
            avar.extend_from_slice(&f2(from));
            avar.extend_from_slice(&f2(to));
        }
        assert_eq!(normalize(&[wght.clone()], Some(&avar), &[650.0]), [0.25]);
        assert_eq!(normalize(&[wght], Some(&avar), &[775.0]), [0.625], "between two pairs: linear");
    }

    #[test]
    fn untouched_points_take_their_neighbours_deltas() {
        // A contour of 4 points: 0 and 2 referenced.
        let points = [(0.0, 0.0), (50.0, 0.0), (100.0, 0.0), (150.0, 0.0)];
        let mut deltas = [(10.0, 0.0), (0.0, 0.0), (20.0, 4.0), (0.0, 0.0)];
        let touched = [true, false, true, false];
        infer_untouched(&points, &[3], &mut deltas, &touched);
        // x between the two: interpolated; y the same for both with
        // different deltas: none.
        assert_eq!(deltas[1], (15.0, 0.0));
        assert_eq!(deltas[3], (20.0, 0.0), "x beyond the larger: its delta");
        // One referenced point moves its whole contour; a contour of
        // none stays.
        let mut deltas = [(3.0, 4.0), (0.0, 0.0), (0.0, 0.0), (0.0, 0.0)];
        infer_untouched(&points, &[1, 3], &mut deltas, &[true, false, false, false]);
        assert_eq!(deltas, [(3.0, 4.0), (3.0, 4.0), (0.0, 0.0), (0.0, 0.0)]);
    }

    #[test]
    fn hvar_gives_an_advance_delta_through_its_store_and_map() {
        // Version 1.0, the store at 20, no maps.
        let mut hvar = vec![0, 1, 0, 0, 0, 0, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        // The store: format 1, its regions at 12, one data at 22.
        hvar.extend_from_slice(&[0, 1, 0, 0, 0, 12, 0, 1, 0, 0, 0, 22]);
        // One axis, one region: 0 to 1, peaking at 1.
        hvar.extend_from_slice(&[0, 1, 0, 1]);
        for v in [0.0, 1.0, 1.0] {
            hvar.extend_from_slice(&f2(v));
        }
        // Two items, byte deltas of region 0: +10 and -20.
        hvar.extend_from_slice(&[0, 2, 0, 0, 0, 1, 0, 0, 10, (-20i8) as u8]);
        assert_eq!(advance_delta(&hvar, 0, &[1.0]), Some(10.0));
        assert_eq!(advance_delta(&hvar, 1, &[0.5]), Some(-10.0));
        assert_eq!(advance_delta(&hvar, 1, &[-0.5]), Some(0.0), "outside the region");
        assert_eq!(advance_delta(&hvar, 2, &[1.0]), None, "no such item");
        // A map (format 0, 1-byte entries, 1 bit of inner): glyph 0 is
        // item 1, glyph 1 item 0, and glyphs past the map the last's.
        let map = hvar.len() as u32;
        hvar[8..12].copy_from_slice(&map.to_be_bytes());
        hvar.extend_from_slice(&[0, 0, 0, 2, 1, 0]);
        assert_eq!(advance_delta(&hvar, 0, &[1.0]), Some(-20.0));
        assert_eq!(advance_delta(&hvar, 1, &[1.0]), Some(10.0));
        assert_eq!(advance_delta(&hvar, 7, &[1.0]), Some(10.0));
    }

    #[test]
    fn fvar_has_the_axes_and_named_instances() {
        let font = crate::win32::fontvar::test_font::variable_font();
        let data = crate::win32::fonts::FaceData::parse(std::sync::Arc::new(font), 0);
        let fvar = data.table(b"fvar").unwrap();
        assert_eq!(axes(fvar), [Axis { tag: *b"wght", min: 100.0, default: 400.0, max: 900.0, hidden: false, name_id: 256 }]);
        assert_eq!(instances(fvar), [Instance { name_id: 257, values: vec![900.0] }, Instance { name_id: 258, values: vec![100.0] }]);
    }
}

/// A small variable TrueType font for tests: one axis (`wght`, 100 to
/// 900, 400 by default), glyph 1 a 500-unit square (advance 600) whose
/// `gvar` moves two of its points and its right phantom point towards
/// 900 (the others inferred), glyph 2 that square placed 10 units right,
/// moved back towards 100.
#[cfg(test)]
pub(crate) mod test_font {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    fn sfnt(tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut out = vec![0, 1, 0, 0];
        out.extend_from_slice(&(tables.len() as u16).to_be_bytes());
        out.extend_from_slice(&[0; 6]);
        let mut at = 12 + 16 * tables.len();
        let mut body = Vec::new();
        for (tag, data) in tables {
            out.extend_from_slice(*tag);
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&(at as u32).to_be_bytes());
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            body.extend_from_slice(data);
            while body.len() % 4 != 0 {
                body.push(0);
            }
            at = 12 + 16 * tables.len() + body.len();
        }
        out.extend_from_slice(&body);
        out
    }

    fn fixed(v: f32) -> [u8; 4] {
        ((v * 65536.0) as i32).to_be_bytes()
    }

    pub(crate) fn variable_font() -> Vec<u8> {
        let mut head = vec![0; 54];
        head[0..4].copy_from_slice(&[0, 1, 0, 0]);
        head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
        head[18..20].copy_from_slice(&1000u16.to_be_bytes());
        head[50..52].copy_from_slice(&1u16.to_be_bytes());
        let mut maxp = vec![0, 0, 0x50, 0, 0, 0];
        maxp[4..6].copy_from_slice(&3u16.to_be_bytes());
        let mut hhea = vec![0; 36];
        hhea[0..4].copy_from_slice(&[0, 1, 0, 0]);
        hhea[4..6].copy_from_slice(&800i16.to_be_bytes());
        hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes());
        hhea[34..36].copy_from_slice(&3u16.to_be_bytes());
        let hmtx: Vec<u8> = [(500u16, 0i16), (600, 0), (600, 10)].iter().flat_map(|&(a, l)| [a.to_be_bytes(), l.to_be_bytes()].concat()).collect();
        // Glyph 1: one contour (0,0) (0,500) (500,500) (500,0), words.
        let mut square = Vec::new();
        for v in [1i16, 0, 0, 500, 500, 3, 0] {
            square.extend_from_slice(&v.to_be_bytes());
        }
        square.extend_from_slice(&[1, 1, 1, 1]);
        for v in [0i16, 0, 500, 0, 0, 500, 0, -500] {
            square.extend_from_slice(&v.to_be_bytes());
        }
        // Glyph 2: glyph 1 at (10, 0) (word arguments, x and y values).
        let mut composite = Vec::new();
        for v in [-1i16, 10, 0, 510, 500, 3, 1, 10, 0] {
            composite.extend_from_slice(&v.to_be_bytes());
        }
        let glyf = [square.clone(), composite.clone()].concat();
        let loca: Vec<u8> = [0u32, 0, square.len() as u32, glyf.len() as u32].iter().flat_map(|v| v.to_be_bytes()).collect();
        // fvar: the axis, then two instances (900 and 100).
        let mut fvar = vec![0, 1, 0, 0, 0, 16, 0, 2, 0, 1, 0, 20, 0, 2, 0, 8];
        fvar.extend_from_slice(b"wght");
        for v in [100.0, 400.0, 900.0] {
            fvar.extend_from_slice(&fixed(v));
        }
        fvar.extend_from_slice(&[0, 0, 1, 0]);
        for (name, v) in [(257u16, 900.0), (258, 100.0)] {
            fvar.extend_from_slice(&name.to_be_bytes());
            fvar.extend_from_slice(&[0, 0]);
            fvar.extend_from_slice(&fixed(v));
        }
        // gvar: glyph 1, one tuple of its own peak (+1) and points (0, 2
        // and the right phantom, 5): x 0, 100, 100; y 0, 50, 0.
        let one = [0, 1, 0, 10, 0, 13, 0xA0, 0, 0x40, 0, 3, 2, 0, 2, 3, 2, 0, 100, 100, 2, 0, 50, 0];
        // Glyph 2: the shared tuple (-1), shared points "all" (its
        // component's offset and four phantoms): x -10, 0...; y 0....
        let two = [0x80, 1, 0, 8, 0, 4, 0, 0, 0, 0, 0xF6, 0x83, 0x84];
        let mut gvar = vec![0, 1, 0, 0, 0, 1, 0, 1, 0, 0, 0, 36, 0, 3, 0, 1, 0, 0, 0, 40];
        let first = one.len() as u32 + one.len() as u32 % 2;
        for v in [0u32, 0, first, first + two.len() as u32] {
            gvar.extend_from_slice(&v.to_be_bytes());
        }
        gvar.extend_from_slice(&(-16384i16).to_be_bytes());
        gvar.extend_from_slice(&[0, 0]);
        gvar.extend_from_slice(&one);
        if one.len() % 2 == 1 {
            gvar.push(0);
        }
        gvar.extend_from_slice(&two);
        sfnt(&[(b"head", head), (b"maxp", maxp), (b"hhea", hhea), (b"hmtx", hmtx), (b"loca", loca), (b"glyf", glyf), (b"fvar", fvar), (b"gvar", gvar)])
    }
}
