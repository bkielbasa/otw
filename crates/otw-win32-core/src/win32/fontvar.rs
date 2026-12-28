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

/// A named instance of `fvar`: its subfamily name's `name` entry, a
/// value for each axis, and its PostScript name's entry if it has one.
#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    pub name_id: u16,
    pub values: Vec<f32>,
    pub postscript_name_id: Option<u16>,
}

/// The most axes a font read here varies along (fonts have one to a
/// dozen or so); one that says it has more is not varied (#2473).
const MAX_AXES: usize = 256;

/// The axes of an `fvar` table (none if it is not one). Whatever the
/// file says, each default is within its axis's range.
pub fn axes(fvar: &[u8]) -> Vec<Axis> {
    let (Some(offset), Some(count), Some(size)) = (be16(fvar, 4), be16(fvar, 8), be16(fvar, 10)) else { return Vec::new() };
    if be16(fvar, 0) != Some(1) || size < 20 || count as usize > MAX_AXES {
        return Vec::new();
    }
    (0..count as usize)
        .map_while(|i| {
            let at = offset as usize + i * size as usize;
            let tag = fvar.get(at..at + 4)?;
            let (min, default, max) = (fixed(be32(fvar, at + 4)?), fixed(be32(fvar, at + 8)?), fixed(be32(fvar, at + 12)?));
            Some(Axis {
                tag: [tag[0], tag[1], tag[2], tag[3]],
                min: min.min(default),
                default,
                max: max.max(default),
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
    if be16(fvar, 0) != Some(1) || size < 4 + axes * 4 || axes > MAX_AXES {
        return Vec::new();
    }
    let first = offset as usize + axes * axis_size as usize;
    (0..count as usize)
        .map_while(|i| {
            let at = first + i * size;
            let name_id = be16(fvar, at)?;
            let values = (0..axes).map(|a| be32(fvar, at + 4 + a * 4).map(fixed)).collect::<Option<Vec<f32>>>()?;
            // The PostScript name's entry follows the values when the
            // instance is 2 bytes longer; 0xFFFF is none.
            let postscript_name_id = if size >= 6 + axes * 4 { be16(fvar, at + 4 + axes * 4).filter(|&id| id != 0xFFFF) } else { None };
            Some(Instance { name_id, values, postscript_name_id })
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

/// The place in `gvar` of a glyph's variation data; none for a glyph
/// that does not vary.
fn glyph_variations(gvar: &[u8], glyph: u16) -> Option<&[u8]> {
    let glyphs = be16(gvar, 12)?;
    let long = be16(gvar, 14)? & 1 != 0;
    let array = be32(gvar, 16)? as usize;
    if glyph >= glyphs || be16(gvar, 4)? as usize > MAX_AXES {
        return None;
    }
    let offset = |g: usize| if long { be32(gvar, 20 + g * 4).map(|v| v as usize) } else { be16(gvar, 20 + g * 2).map(|v| v as usize * 2) };
    let (start, end) = (offset(glyph as usize)?, offset(glyph as usize + 1)?);
    if end <= start {
        return None;
    }
    gvar.get(array + start..array + end)
}

/// How many variations of `glyph` [`glyph_deltas`] reads, each with a
/// delta for every point: what it costs.
pub fn variations(gvar: &[u8], glyph: u16) -> usize {
    glyph_variations(gvar, glyph).and_then(|data| be16(data, 0)).map_or(0, |tuples| usize::from(tuples & 0x0FFF))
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
    let data = glyph_variations(gvar, glyph)?;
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
    // (Each region used has a triple for every axis.)
    if inner >= items || be16(store, regions)? as usize > MAX_AXES {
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

/// The change of a glyph's advance height at `coords` by `VVAR` (laid
/// out as `HVAR` up to its advance mapping).
pub fn vertical_advance_delta(vvar: &[u8], glyph: u16, coords: &[f32]) -> Option<f32> {
    advance_delta(vvar, glyph, coords)
}

/// The change at `coords` of the font-wide value `MVAR` keeps under
/// `tag` (e.g. `xhgt`, the x-height; `hcla`, the Windows ascent): 0 for
/// a value it does not vary.
pub fn metric_delta(mvar: &[u8], tag: &[u8; 4], coords: &[f32]) -> f32 {
    if coords.iter().all(|&c| c == 0.0) {
        return 0.0;
    }
    let (Some(size), Some(count), Some(store)) = (be16(mvar, 6), be16(mvar, 8), be16(mvar, 10)) else { return 0.0 };
    let (size, store) = (size as usize, store as usize);
    if be16(mvar, 0) != Some(1) || size < 8 || store == 0 {
        return 0.0;
    }
    let Some(store) = mvar.get(store..) else { return 0.0 };
    (0..count as usize)
        .map(|i| 12 + i * size)
        .find(|&at| mvar.get(at..at + 4) == Some(tag.as_slice()))
        .and_then(|at| item_delta(store, be16(mvar, at + 4)? as usize, be16(mvar, at + 6)? as usize, coords))
        .unwrap_or(0.0)
}

/// A named value (or range of values) of one axis in `STAT`: the axis's
/// tag, the range (one value: from it to it), and the `name` entry of
/// its name.
#[derive(Clone, Debug, PartialEq)]
pub struct AxisValue {
    pub tag: [u8; 4],
    pub min: f32,
    pub max: f32,
    pub name_id: u16,
}

/// The named axis values of a `STAT` table, in its order: formats 1
/// (a value), 2 (a range around a nominal value) and 3 (a value linked
/// to another, e.g. Regular to Bold). Format 4 names a combination of
/// several axes' values, no one axis's, and is left out.
pub fn axis_values(stat: &[u8]) -> Vec<AxisValue> {
    let (Some(size), Some(count), Some(axes), Some(values), Some(offsets)) = (be16(stat, 4), be16(stat, 6), be32(stat, 8), be16(stat, 12), be32(stat, 14))
    else {
        return Vec::new();
    };
    if be16(stat, 0) != Some(1) || size < 8 {
        return Vec::new();
    }
    let tag_of = |axis: u16| -> Option<[u8; 4]> {
        if axis >= count {
            return None;
        }
        let at = axes as usize + axis as usize * size as usize;
        stat.get(at..at + 4).map(|t| [t[0], t[1], t[2], t[3]])
    };
    let offsets = offsets as usize;
    (0..values as usize)
        .filter_map(|i| {
            let at = offsets + be16(stat, offsets + i * 2)? as usize;
            let format = be16(stat, at)?;
            let tag = tag_of(be16(stat, at + 2)?)?;
            let name_id = be16(stat, at + 6)?;
            let value = fixed(be32(stat, at + 8)?);
            let (min, max) = match format {
                1 | 3 => (value, value),
                2 => (fixed(be32(stat, at + 12)?), fixed(be32(stat, at + 16)?)),
                _ => return None,
            };
            Some(AxisValue { tag, min, max, name_id })
        })
        .collect()
}

/// DWRITE_FONT_STRETCH (and OS/2's width class) of a `wdth` axis value
/// (percent of normal): the nearest of the nine.
pub fn stretch_of_width(width: f32) -> u32 {
    const WIDTHS: [f32; 9] = [50.0, 62.5, 75.0, 87.5, 100.0, 112.5, 125.0, 150.0, 200.0];
    let nearest = WIDTHS.iter().enumerate().min_by(|a, b| (a.1 - width).abs().total_cmp(&(b.1 - width).abs())).map_or(4, |(i, _)| i);
    nearest as u32 + 1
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
        assert_eq!(
            instances(fvar),
            [Instance { name_id: 257, values: vec![900.0], postscript_name_id: None }, Instance { name_id: 258, values: vec![100.0], postscript_name_id: None }]
        );
    }

    fn full_font_table(tag: &[u8; 4]) -> Vec<u8> {
        let font = crate::win32::fontvar::test_font::full_variable_font();
        let data = crate::win32::fonts::FaceData::parse(std::sync::Arc::new(font), 0);
        data.table(tag).unwrap().to_vec()
    }

    #[test]
    fn an_instance_may_have_a_postscript_name_of_its_own() {
        let fvar = full_font_table(b"fvar");
        let found = instances(&fvar);
        assert_eq!(found.iter().map(|i| (i.name_id, i.values[0])).collect::<Vec<_>>(), [(257, 100.0), (258, 400.0), (259, 700.0), (260, 900.0)]);
        assert_eq!(found.iter().map(|i| i.postscript_name_id).collect::<Vec<_>>(), [None, None, None, Some(261)], "0xFFFF is none");
    }

    #[test]
    fn mvar_varies_a_font_wide_value_by_its_tag() {
        let mvar = full_font_table(b"MVAR");
        assert_eq!(metric_delta(&mvar, b"hcla", &[1.0]), 100.0);
        assert_eq!(metric_delta(&mvar, b"hcla", &[0.5]), 50.0);
        assert_eq!(metric_delta(&mvar, b"xhgt", &[1.0]), 50.0);
        assert_eq!(metric_delta(&mvar, b"xhgt", &[-1.0]), 0.0, "outside the region");
        assert_eq!(metric_delta(&mvar, b"cpht", &[1.0]), 0.0, "a value it does not vary");
        assert_eq!(metric_delta(&mvar, b"hcla", &[0.0]), 0.0, "the default instance");
        assert_eq!(metric_delta(&mvar[..10], b"hcla", &[1.0]), 0.0, "a cut-off table");
    }

    #[test]
    fn vvar_varies_a_glyphs_advance_height() {
        let vvar = full_font_table(b"VVAR");
        assert_eq!(vertical_advance_delta(&vvar, 1, &[1.0]), Some(40.0));
        assert_eq!(vertical_advance_delta(&vvar, 1, &[0.25]), Some(10.0));
        assert_eq!(vertical_advance_delta(&vvar, 2, &[1.0]), Some(0.0));
    }

    #[test]
    fn stat_names_axis_values_and_ranges_but_no_combinations() {
        let stat = full_font_table(b"STAT");
        assert_eq!(
            axis_values(&stat),
            [
                AxisValue { tag: *b"wght", min: 100.0, max: 100.0, name_id: 257 },
                AxisValue { tag: *b"wght", min: 400.0, max: 400.0, name_id: 258 },
                AxisValue { tag: *b"wght", min: 600.0, max: 800.0, name_id: 259 },
            ]
        );
        assert!(axis_values(&stat[..12]).is_empty());
    }

    #[test]
    fn a_width_is_the_nearest_of_the_nine_stretches() {
        assert_eq!(stretch_of_width(100.0), 5);
        assert_eq!(stretch_of_width(75.0), 3);
        assert_eq!(stretch_of_width(80.0), 3);
        assert_eq!(stretch_of_width(30.0), 1);
        assert_eq!(stretch_of_width(300.0), 9);
    }
}

/// A small variable TrueType font for tests: one axis (`wght`, 100 to
/// 900, 400 by default), glyph 1 a 500-unit square (advance 600) whose
/// `gvar` moves two of its points and its right phantom point towards
/// 900 (the others inferred), glyph 2 that square placed 10 units right,
/// moved back towards 100.
#[cfg(any(test, feature = "testing"))]
pub mod test_font {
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

    pub fn variable_font() -> Vec<u8> {
        let tables = base_tables();
        sfnt(&tables.iter().map(|(t, d)| (t, d.clone())).collect::<Vec<_>>())
    }

    fn base_tables() -> Vec<([u8; 4], Vec<u8>)> {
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
        vec![(*b"head", head), (*b"maxp", maxp), (*b"hhea", hhea), (*b"hmtx", hmtx), (*b"loca", loca), (*b"glyf", glyf), (*b"fvar", fvar), (*b"gvar", gvar)]
    }

    /// An item variation store of one region (0 to +1 on the one axis,
    /// peaking at +1) and one item per delta, 16-bit.
    pub fn store(deltas: &[i16]) -> Vec<u8> {
        let mut out = vec![0, 1, 0, 0, 0, 12, 0, 1, 0, 0, 0, 22];
        out.extend_from_slice(&[0, 1, 0, 1, 0, 0, 0x40, 0, 0x40, 0]);
        out.extend_from_slice(&(deltas.len() as u16).to_be_bytes());
        out.extend_from_slice(&[0, 1, 0, 1, 0, 0]);
        for d in deltas {
            out.extend_from_slice(&d.to_be_bytes());
        }
        out
    }

    /// A `name` table of these (id, English text) entries, Windows
    /// Unicode.
    pub fn name_table(entries: &[(u16, &str)]) -> Vec<u8> {
        let mut out = vec![0, 0];
        out.extend_from_slice(&(entries.len() as u16).to_be_bytes());
        out.extend_from_slice(&(6 + entries.len() as u16 * 12).to_be_bytes());
        let mut strings = Vec::new();
        for &(id, text) in entries {
            let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
            for v in [3u16, 1, 0x409, id, bytes.len() as u16, strings.len() as u16] {
                out.extend_from_slice(&v.to_be_bytes());
            }
            strings.extend_from_slice(&bytes);
        }
        out.extend_from_slice(&strings);
        out
    }

    /// `variable_font` with names, OS/2, vertical metrics and the
    /// tables that vary the rest (#392): four named instances (Thin
    /// 100, Regular 400 (the default), Bold 700, Black 900 with a
    /// PostScript name of its own); `MVAR` adding up to 100 to the
    /// Windows ascent and 50 to the x-height towards 900; `vmtx` (each
    /// glyph 1000 high, 100 above its box) with `VVAR` adding up to 40
    /// to glyph 1's height; `STAT` naming weights 100 (Thin), 400
    /// (Regular, linked to 700), 600 to 800 (Bold) and a format-4
    /// combination.
    pub fn full_variable_font() -> Vec<u8> {
        let mut tables: Vec<([u8; 4], Vec<u8>)> = base_tables().into_iter().filter(|(t, _)| t != b"fvar").collect();
        let mut fvar = vec![0, 1, 0, 0, 0, 16, 0, 2, 0, 1, 0, 20, 0, 4, 0, 10];
        fvar.extend_from_slice(b"wght");
        for v in [100.0, 400.0, 900.0] {
            fvar.extend_from_slice(&fixed(v));
        }
        fvar.extend_from_slice(&[0, 0, 1, 0]);
        for (name, v, ps) in [(257u16, 100.0, 0xFFFFu16), (258, 400.0, 0xFFFF), (259, 700.0, 0xFFFF), (260, 900.0, 261)] {
            fvar.extend_from_slice(&name.to_be_bytes());
            fvar.extend_from_slice(&[0, 0]);
            fvar.extend_from_slice(&fixed(v));
            fvar.extend_from_slice(&ps.to_be_bytes());
        }
        let name = name_table(&[
            (1, "Test Var"),
            (2, "Regular"),
            (4, "Test Var Regular"),
            (6, "TestVar-Regular"),
            (256, "Weight"),
            (257, "Thin"),
            (258, "Regular"),
            (259, "Bold"),
            (260, "Black"),
            (261, "TestVar-Heavy"),
        ]);
        let mut os2 = vec![0; 96];
        os2[0..2].copy_from_slice(&4u16.to_be_bytes());
        os2[4..6].copy_from_slice(&400u16.to_be_bytes());
        os2[6..8].copy_from_slice(&5u16.to_be_bytes());
        os2[62..64].copy_from_slice(&0x40u16.to_be_bytes());
        os2[74..76].copy_from_slice(&900u16.to_be_bytes());
        os2[76..78].copy_from_slice(&250u16.to_be_bytes());
        os2[86..88].copy_from_slice(&450u16.to_be_bytes());
        os2[88..90].copy_from_slice(&650u16.to_be_bytes());
        // MVAR: two records of 8 bytes, the store after them.
        let mut mvar = vec![0, 1, 0, 0, 0, 0, 0, 8, 0, 2, 0, 28];
        mvar.extend_from_slice(b"hcla");
        mvar.extend_from_slice(&[0, 0, 0, 0]);
        mvar.extend_from_slice(b"xhgt");
        mvar.extend_from_slice(&[0, 0, 0, 1]);
        mvar.extend_from_slice(&store(&[100, 50]));
        let mut vhea = vec![0; 36];
        vhea[0..4].copy_from_slice(&[0, 1, 0x10, 0]);
        vhea[34..36].copy_from_slice(&3u16.to_be_bytes());
        let vmtx: Vec<u8> = (0..3).flat_map(|_| [1000u16.to_be_bytes(), 100i16.to_be_bytes()].concat()).collect();
        let mut vvar = vec![0, 1, 0, 0, 0, 0, 0, 24];
        vvar.extend_from_slice(&[0; 16]);
        vvar.extend_from_slice(&store(&[0, 40, 0]));
        // STAT 1.1: one design axis, four values.
        let mut stat = vec![0, 1, 0, 1, 0, 8, 0, 1, 0, 0, 0, 20, 0, 4, 0, 0, 0, 28, 0, 2];
        stat.extend_from_slice(b"wght");
        stat.extend_from_slice(&[1, 0, 0, 0]);
        for offset in [8u16, 20, 36, 56] {
            stat.extend_from_slice(&offset.to_be_bytes());
        }
        stat.extend_from_slice(&[0, 1, 0, 0, 0, 0, 1, 1]);
        stat.extend_from_slice(&fixed(100.0));
        stat.extend_from_slice(&[0, 3, 0, 0, 0, 2, 1, 2]);
        stat.extend_from_slice(&fixed(400.0));
        stat.extend_from_slice(&fixed(700.0));
        stat.extend_from_slice(&[0, 2, 0, 0, 0, 0, 1, 3]);
        for v in [700.0, 600.0, 800.0] {
            stat.extend_from_slice(&fixed(v));
        }
        stat.extend_from_slice(&[0, 4, 0, 1, 0, 0, 1, 4, 0, 0]);
        stat.extend_from_slice(&fixed(900.0));
        tables.extend([
            (*b"fvar", fvar),
            (*b"name", name),
            (*b"OS/2", os2),
            (*b"MVAR", mvar),
            (*b"vhea", vhea),
            (*b"vmtx", vmtx),
            (*b"VVAR", vvar),
            (*b"STAT", stat),
        ]);
        tables.sort_by_key(|t| t.0);
        sfnt(&tables.iter().map(|(t, d)| (t, d.clone())).collect::<Vec<_>>())
    }
}
